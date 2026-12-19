using System.ComponentModel;

// 启动失败诊断（2026-12-19 笔记本客户现场）：service.log 原只有
// `broker=stopped error=Win32Exception hresult=80004005`，而 Win32Exception 的
// HResult 固定是 E_FAIL，真实 Win32 错误码丢失，无法定位服务为何起不来。
// 只拼稳定 token：阶段名固定、不落异常 Message（可能含设备路径/身份）。
internal static class BrokerStartupLog
{
    public static string StageLine(string stage) => $"broker=stage name={stage}";

    public static string Stopped(string stage, Exception error)
    {
        // 保留原有 `broker=stopped error=… hresult=…` 前缀，新字段只追加。
        var line = $"broker=stopped error={error.GetType().Name} hresult={error.HResult:X8} stage={stage}";
        if (error is Win32Exception win32)
            line += $" native_error={win32.NativeErrorCode}";
        return line;
    }
}
