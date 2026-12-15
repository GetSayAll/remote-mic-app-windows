// 出包 / CI 前置：构建随包二进制并落地到 src-tauri。
//
// 2026-12-10 起彻底 frida-free：Frida Helper 增强轨（sayall-helper*.exe /
// frida-gadget*.dll / arm64 双载荷）已退役，安装包只携带主程序、MCP 下线提示
// 服务（sayall-mcp.exe）与 phone-service 资源目录。普通键/三键/语音全部由 D2（BthPort ETW +
// SayAllService/采集器）与 ATVV 承担。
//
// 职责：
//   1. 构建 sayall-mcp（下线提示墓碑：只通过 stdio 返回删除配置提示，只出 x64）；
//   2. 复用 stage-bundle-resources.cjs 落地到 src-tauri（单一落地路径）；
//   3. 确保 phone-service 资源目录存在（完整载荷由出包前置的
//      `node scripts/stage-phone-service.cjs` 负责）。
//
// tauri-build 在编译期校验 bundle.resources 路径存在，因此任何会编译
// src-tauri 的环境（本机出包、CI verify、发布流程）都必须先跑本脚本。
const { execFileSync } = require("child_process");
const path = require("path");

const root = path.join(__dirname, "..");

if (process.env.SAYALL_REQUIRE_ARM64_PAYLOAD === "1") {
  console.error(
    "[inputs] arm64 助手/Gadget 双载荷已随 Frida Helper 退役（2026-12-10）；" +
      "SAYALL_REQUIRE_ARM64_PAYLOAD 不再适用，请从构建环境移除该变量。",
  );
  process.exit(3);
}

if (process.argv.includes("--check-arm64")) {
  console.log("[inputs] arm64 助手/Gadget 双载荷已退役：无 arm64 载荷需要检查。");
  process.exit(0);
}

console.log("[inputs] 1/3 构建 MCP 下线提示服务（release，x86_64-pc-windows-msvc）");
execFileSync("cargo", ["build", "--release", "-p", "sayall-mcp"], {
  cwd: root,
  stdio: "inherit",
});

console.log("[inputs] 2/3 落地到 src-tauri（复用 stage-bundle-resources.cjs，单一落地路径）");
execFileSync(process.execPath, [path.join(__dirname, "stage-bundle-resources.cjs")], {
  cwd: root,
  stdio: "inherit",
});

// 手机语音服务资源目录：tauri-build 在编译期校验 bundle.resources 路径，
// cargo 验证回路只需要目录存在；完整载荷（dotnet publish）由出包/发布前置的
// `node scripts/stage-phone-service.cjs` 负责（见该脚本头部说明）。
console.log("[inputs] 3/3 确保 phone-service 资源目录存在（占位；出包前再跑完整暂存）");
execFileSync(process.execPath, [path.join(__dirname, "stage-phone-service.cjs"), "--placeholder"], {
  cwd: root,
  stdio: "inherit",
});
