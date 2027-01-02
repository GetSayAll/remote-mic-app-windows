// 安装包内的手机语音服务载荷（第 6 项，2026-12-04）。
//
// 目标形态：**一个 NSIS 安装包完成全部部署**——服务二进制发布为 win-x64
// 自包含载荷随包分发，安装器在 POSTINSTALL 里用
// `install-service.ps1 -SourceDir <载荷> -RelayServerAllow <安装版 exe>`
// 自动完成：服务注册/换新、relay.allow 重钉（换版后 exe 哈希变化不再需要
// 手工重钉）、驱动确保（幂等）。普通用户机器上**没有 dotnet**，因此打包时
// 必须先发布好自包含载荷；-SourceDir 模式会跳过脚本内的 dotnet publish。
//
// 产物位置：src-tauri/phone-service/（.gitignore 忽略）
//   payload\...                  合并后的自包含发布输出（broker + service）
//   install-service.ps1          部署脚本（运行时由安装器调用）
//   verify-driver-package.ps1    install-service.ps1 的同目录依赖
//
// 用法：
//   node scripts/stage-phone-service.cjs                  # 完整发布（出包/发布前）
//   node scripts/stage-phone-service.cjs --placeholder    # 仅建目录（cargo 验证前置，
//                                                          tauri-build 只校验资源路径存在）
const fs = require("fs");
const path = require("path");
const { execFileSync } = require("child_process");

const root = path.join(__dirname, "..");
const target = path.join(root, "src-tauri", "phone-service");
const payload = path.join(target, "payload");
const placeholderOnly = process.argv.includes("--placeholder");

function ensureDir(dir) {
  fs.mkdirSync(dir, { recursive: true });
}

// 资源目录必须始终存在：tauri-build 在编译期校验 bundle.resources 的路径。
ensureDir(placeholderOnly ? target : payload);

if (!placeholderOnly) {
  const dotnet = process.env.DOTNET || "dotnet";
  const brokerProject = path.join(root, "tools", "phone-hid-broker");
  const serviceProject = path.join(root, "tools", "phone-hid-broker-service");
  for (const project of [brokerProject, serviceProject]) {
    execFileSync(
      dotnet,
      ["publish", project, "-c", "Release", "--self-contained", "true", "-r", "win-x64", "-o", payload],
      { cwd: root, stdio: "inherit" },
    );
  }
  // dotnet publish 的 PreserveNewest 按时间戳判定，payload 中上次暂存的旧
  // profiles/keyboard.json 比源码新时会被跳过（导致服务端缺少 Consumer 报告、
  // SubmitConsumer 抛异常，管理员窗口退格/快捷键注入全失败）。显式覆盖并校验。
  const profilesSource = path.join(brokerProject, "profiles");
  const profilesTarget = path.join(payload, "profiles");
  ensureDir(profilesTarget);
  for (const entry of fs.readdirSync(profilesSource, { withFileTypes: true })) {
    if (!entry.isFile()) continue;
    const source = path.join(profilesSource, entry.name);
    const destination = path.join(profilesTarget, entry.name);
    fs.copyFileSync(source, destination);
    if (!fs.readFileSync(source).equals(fs.readFileSync(destination))) {
      throw new Error(`profiles sync mismatch: ${entry.name}`);
    }
  }
  // RC003 ETW 采集器（Phase 2）：Rust 实现，随服务载荷一起分发；服务 shim 以
  // `--etw-child` 启动它（缺失时 shim 容忍，手机语音不受影响）。
  const cargo = process.env.CARGO || "cargo";
  execFileSync(cargo, ["build", "-p", "sayall-bth-etw-collector", "--release"], {
    cwd: root,
    stdio: "inherit",
  });
  const collectorExe = path.join(root, "target", "release", "sayall-bth-etw-collector.exe");
  if (!fs.existsSync(collectorExe)) {
    throw new Error(`collector build incomplete: missing ${collectorExe}`);
  }
  fs.copyFileSync(collectorExe, path.join(payload, "sayall-bth-etw-collector.exe"));
  for (const script of ["install-service.ps1", "verify-driver-package.ps1"]) {
    fs.copyFileSync(path.join(serviceProject, script), path.join(target, script));
  }
  const brokerExe = path.join(payload, "PhoneHidBroker.exe");
  if (!fs.existsSync(brokerExe)) {
    throw new Error(`payload incomplete: missing ${brokerExe}`);
  }
  if (!fs.existsSync(path.join(payload, "sayall-bth-etw-collector.exe"))) {
    throw new Error("payload incomplete: missing sayall-bth-etw-collector.exe");
  }
  const size = fs
    .readdirSync(payload, { withFileTypes: true })
    .filter((entry) => entry.isFile())
    .reduce((sum, entry) => sum + fs.statSync(path.join(payload, entry.name)).size, 0);
  console.log(`[phone-service] payload staged: ${(size / 1024 / 1024).toFixed(1)} MiB -> ${payload}`);
} else {
  console.log(`[phone-service] placeholder ensured: ${target}`);
}
