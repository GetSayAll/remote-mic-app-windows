using System.Diagnostics;
using System.Runtime.InteropServices;

// Phase 2 延迟修复（2026-12-05 真机定位）：ETW 实时事件投递到 Session 0 的
// SYSTEM 消费者约有 1.3 秒固有延迟；上游 Remote Buddy 在用户交互会话内消费
// 没有此问题。服务因此把采集器启动到活动控制台会话：取该会话用户令牌的
// 链接（提权）令牌，CreateProcessAsUser 到 winsta0\default。
internal static class UserSessionLauncher
{
    const int TokenLinkedToken = 19; // TOKEN_INFORMATION_CLASS.TokenLinkedToken
    const int TokenSessionId = 12; // TOKEN_INFORMATION_CLASS.TokenSessionId
    const int SecurityImpersonation = 2;
    const int TokenPrimary = 1;
    const uint MAXIMUM_ALLOWED = 0x02000000;
    const uint TOKEN_ASSIGN_PRIMARY = 0x0001;
    const uint TOKEN_DUPLICATE = 0x0002;
    const uint TOKEN_QUERY = 0x0008;
    const uint CREATE_UNICODE_ENVIRONMENT = 0x00000400;
    const uint STARTF_USESHOWWINDOW = 0x00000001;
    const short SW_HIDE = 0;

    static readonly string LauncherLog = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.CommonDocuments),
        "sayall-etw-launcher.log");

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct STARTUPINFO
    {
        public uint cb;
        public string? lpReserved;
        public string? lpDesktop;
        public string? lpTitle;
        public uint dwX;
        public uint dwY;
        public uint dwXSize;
        public uint dwYSize;
        public uint dwXCountChars;
        public uint dwYCountChars;
        public uint dwFillAttribute;
        public uint dwFlags;
        public short wShowWindow;
        public short cbReserved2;
        public IntPtr lpReserved2;
        public IntPtr hStdInput;
        public IntPtr hStdOutput;
        public IntPtr hStdError;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct PROCESS_INFORMATION
    {
        public IntPtr hProcess;
        public IntPtr hThread;
        public uint dwProcessId;
        public uint dwThreadId;
    }

    [DllImport("kernel32.dll")]
    static extern uint WTSGetActiveConsoleSessionId();

    [DllImport("kernel32.dll")]
    static extern IntPtr GetCurrentProcess();

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool OpenProcessToken(IntPtr processHandle, uint desiredAccess, out IntPtr tokenHandle);

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool SetTokenInformation(IntPtr tokenHandle, int tokenInformationClass,
        ref uint tokenInformation, uint tokenInformationLength);

    [DllImport("wtsapi32.dll", SetLastError = true)]
    static extern bool WTSQueryUserToken(uint sessionId, out IntPtr phToken);

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool DuplicateTokenEx(IntPtr existingToken, uint access, IntPtr attrs,
        int impLevel, int tokenType, out IntPtr newToken);

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool GetTokenInformation(IntPtr token, int infoClass, out IntPtr info,
        uint len, out uint retLen);

    [DllImport("userenv.dll", SetLastError = true)]
    static extern bool CreateEnvironmentBlock(out IntPtr env, IntPtr token, bool inherit);

    [DllImport("userenv.dll")]
    static extern bool DestroyEnvironmentBlock(IntPtr env);

    [DllImport("kernel32.dll")]
    static extern bool CloseHandle(IntPtr handle);

    [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool CreateProcessAsUserW(IntPtr token, string? applicationName, string commandLine,
        IntPtr processAttributes, IntPtr threadAttributes, bool inheritHandles, uint creationFlags,
        IntPtr environment, string currentDirectory, ref STARTUPINFO startupInfo,
        out PROCESS_INFORMATION processInformation);

    internal static void Note(string line)
    {
        try
        {
            const long MaxLogBytes = 512 * 1024;
            var info = new FileInfo(LauncherLog);
            if (info.Exists && info.Length > MaxLogBytes)
            {
                File.Move(LauncherLog, LauncherLog + ".1", overwrite: true);
            }
        }
        catch
        {
            /* 轮转失败不影响追加 */
        }
        try
        {
            File.AppendAllText(LauncherLog, DateTime.Now.ToString("o") + " " + line + "\n");
        }
        catch
        {
        }
    }

    /// 用服务自身的 SYSTEM 令牌启动到控制台会话。权限路径：OpenProcessToken
    /// → DuplicateTokenEx → SetTokenInformation(TokenSessionId, 需 SeTcb)
    /// → CreateProcessAsUser(winsta0\default)。ETW 由 SYSTEM 建立，标准用户
    /// 也能获得低延迟采集（不依赖用户的提权令牌）。
    static int TryStartSystemToken(string exe, List<string> arguments, string workingDirectory, uint sessionId)
    {
        IntPtr processToken = IntPtr.Zero;
        IntPtr primary = IntPtr.Zero;
        IntPtr env = IntPtr.Zero;
        try
        {
            if (!OpenProcessToken(GetCurrentProcess(),
                    TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY, out processToken))
            {
                Note($"failed reason=open_process_token err={Marshal.GetLastWin32Error()}");
                return 0;
            }
            if (!DuplicateTokenEx(processToken, MAXIMUM_ALLOWED, IntPtr.Zero,
                    SecurityImpersonation, TokenPrimary, out primary))
            {
                Note($"failed reason=duplicate_system err={Marshal.GetLastWin32Error()}");
                return 0;
            }
            var session = sessionId;
            if (!SetTokenInformation(primary, TokenSessionId, ref session, sizeof(uint)))
            {
                Note($"failed reason=set_session err={Marshal.GetLastWin32Error()}");
                return 0;
            }
            if (!CreateEnvironmentBlock(out env, primary, false)) env = IntPtr.Zero;
            var commandLine = "\"" + exe + "\" " + string.Join(" ", arguments.Select(Quote));
            var startup = new STARTUPINFO
            {
                cb = (uint)Marshal.SizeOf<STARTUPINFO>(),
                lpDesktop = @"winsta0\default",
                dwFlags = STARTF_USESHOWWINDOW,
                wShowWindow = SW_HIDE,
            };
            if (!CreateProcessAsUserW(primary, null, commandLine, IntPtr.Zero, IntPtr.Zero,
                    false, CREATE_UNICODE_ENVIRONMENT, env, workingDirectory,
                    ref startup, out var info))
            {
                Note($"failed reason=create_system err={Marshal.GetLastWin32Error()}");
                return 0;
            }
            CloseHandle(info.hThread);
            CloseHandle(info.hProcess);
            Note($"started pid={info.dwProcessId} session={sessionId} token=system");
            return (int)info.dwProcessId;
        }
        finally
        {
            if (env != IntPtr.Zero) DestroyEnvironmentBlock(env);
            if (primary != IntPtr.Zero) CloseHandle(primary);
            if (processToken != IntPtr.Zero) CloseHandle(processToken);
        }
    }

    /// <summary>启动到活动控制台会话；成功返回 pid，失败返回 0（原因写公共日志）。
    /// `useSystemToken` = 用服务自身的 SYSTEM 令牌（改成本会话）启动：标准用户
    /// 拿不到提权令牌，但 ETW 会话由 SYSTEM 启动就不依赖用户权限。
    /// `usedSystemToken` 回报实际使用的令牌（SYSTEM 创建失败时内部回落为 false）。</summary>
    public static int TryStart(string exe, List<string> arguments, string workingDirectory,
        out int launchedSession, out bool usedSystemToken, bool useSystemToken = true)
    {
        launchedSession = 0;
        usedSystemToken = false;
        var sessionId = WTSGetActiveConsoleSessionId();
        if (sessionId == 0xFFFFFFFF)
        {
            Note("failed reason=no_active_console");
            return 0;
        }
        launchedSession = (int)sessionId;
        if (useSystemToken)
        {
            var pid = TryStartSystemToken(exe, arguments, workingDirectory, sessionId);
            if (pid != 0)
            {
                usedSystemToken = true;
                return pid;
            }
            Note("fallback reason=system_token_failed token=user");
        }
        if (!WTSQueryUserToken(sessionId, out var userToken))
        {
            Note($"failed reason=wts_query err={Marshal.GetLastWin32Error()}");
            return 0;
        }
        IntPtr elevated = IntPtr.Zero;
        try
        {
            // 用户是管理员时取链接提权令牌（ETW 实时会话需要管理员权限）；
            // 拿不到时退回普通用户令牌（采集会以访问拒绝失败并落日志）。
            if (!GetTokenInformation(userToken, TokenLinkedToken, out elevated, (uint)IntPtr.Size, out _))
            {
                elevated = IntPtr.Zero;
            }
            var sourceToken = elevated != IntPtr.Zero ? elevated : userToken;
            if (!DuplicateTokenEx(sourceToken, MAXIMUM_ALLOWED, IntPtr.Zero,
                    SecurityImpersonation, TokenPrimary, out var primary))
            {
                Note($"failed reason=duplicate err={Marshal.GetLastWin32Error()}");
                return 0;
            }
            try
            {
                CreateEnvironmentBlock(out var env, primary, false);
                try
                {
                    var commandLine = "\"" + exe + "\" " + string.Join(" ", arguments.Select(Quote));
                    var startup = new STARTUPINFO
                    {
                        cb = (uint)Marshal.SizeOf<STARTUPINFO>(),
                        lpDesktop = @"winsta0\default",
                        dwFlags = STARTF_USESHOWWINDOW,
                        wShowWindow = SW_HIDE,
                    };
                    if (!CreateProcessAsUserW(primary, null, commandLine, IntPtr.Zero, IntPtr.Zero,
                            false, CREATE_UNICODE_ENVIRONMENT, env, workingDirectory,
                            ref startup, out var info))
                    {
                        Note($"failed reason=create err={Marshal.GetLastWin32Error()}");
                        return 0;
                    }
                    CloseHandle(info.hThread);
                    CloseHandle(info.hProcess);
                    Note($"started pid={info.dwProcessId} session={sessionId} token=user");
                    return (int)info.dwProcessId;
                }
                finally
                {
                    if (env != IntPtr.Zero) DestroyEnvironmentBlock(env);
                }
            }
            finally
            {
                CloseHandle(primary);
            }
        }
        finally
        {
            if (elevated != IntPtr.Zero) CloseHandle(elevated);
            CloseHandle(userToken);
        }
    }

    static string Quote(string value) => value.Contains(' ')
        ? "\"" + value.Replace("\"", "\\\"") + "\""
        : value;

    /// <summary>该会话当前是否有已登录用户（注销后为 false，登录屏只剩 winlogon）。
    /// 采集器退出时用它区分「普通崩溃（会话仍在→重启用）」与「注销/会话终止
    /// （→服务侧 fail-open 恢复键盘）」。</summary>
    public static bool HasLoggedOnUser(int sessionId)
    {
        if (sessionId <= 0) return false;
        if (!WTSQueryUserToken((uint)sessionId, out var token)) return false;
        CloseHandle(token);
        return true;
    }

    /// <summary>当前活动控制台会话；无控制台时返回 0。</summary>
    public static int ActiveConsoleSession()
    {
        var session = WTSGetActiveConsoleSessionId();
        return session == 0xFFFFFFFF ? 0 : (int)session;
    }

    /// <summary>会话当前是否锁定：有已登录用户（登录屏没有用户令牌）且锁屏界面
    /// LogonUI 运行在该会话。服务在会话已锁定时重启，用它恢复暂停态。</summary>
    public static bool IsSessionLocked(int sessionId)
    {
        if (!HasLoggedOnUser(sessionId)) return false;
        return LogonUiInSession(sessionId);
    }

    static bool LogonUiInSession(int sessionId)
    {
        try
        {
            foreach (var process in Process.GetProcessesByName("LogonUI"))
            {
                using (process)
                {
                    try
                    {
                        if (process.SessionId == sessionId) return true;
                    }
                    catch (Exception)
                    {
                    }
                }
            }
        }
        catch (Exception)
        {
        }
        return false;
    }
}
