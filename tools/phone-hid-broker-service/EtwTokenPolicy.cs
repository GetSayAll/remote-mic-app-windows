// 采集器看守的令牌回落策略（issue #603）：个别机器上 SYSTEM 令牌拉起采集器时
// CreateProcessAsUser 成功、子进程却未进 main 就退出，旧看守只会每 5s 无限重试
// SYSTEM。连续秒退两次就改用用户令牌（管理员取链接提权令牌）拉起，用户令牌也
// 秒退两次再切回 SYSTEM，并对连续秒退做有上限的退避；活过观察窗即清零计数。
internal sealed class EtwTokenPolicy
{
    public const int RapidExitThreshold = 2;
    public const long RapidExitMs = 10_000;

    public bool UseSystemToken { get; private set; } = true;

    int rapidStreak;
    int systemRapid;
    int userRapid;

    public int ConsecutiveRapidExits => rapidStreak;

    /// 观察到子进程存活超过观察窗即清零持续计数。
    public void ObserveAlive(long livedMs)
    {
        if (livedMs < RapidExitMs) return;
        rapidStreak = 0;
        systemRapid = 0;
        userRapid = 0;
    }

    /// 子进程退出时调用；返回需要切换令牌模式的原因，null 表示保持当前模式。
    public string? ObserveExit(bool usedSystemToken, long livedMs)
    {
        if (livedMs >= RapidExitMs)
        {
            ObserveAlive(livedMs);
            return null;
        }
        rapidStreak++;
        if (usedSystemToken)
        {
            userRapid = 0;
            if (++systemRapid < RapidExitThreshold) return null;
            systemRapid = 0;
            if (!UseSystemToken) return null;
            UseSystemToken = false;
            return "system_token_rapid_exit";
        }
        systemRapid = 0;
        if (++userRapid < RapidExitThreshold) return null;
        userRapid = 0;
        if (UseSystemToken) return null;
        UseSystemToken = true;
        return "user_token_rapid_exit";
    }

    /// 连续秒退后的重试退避：5s、10s、20s、40s，上限 60s；正常状态为 0。
    public TimeSpan RetryDelay()
    {
        if (rapidStreak <= 0) return TimeSpan.Zero;
        var exponent = Math.Min(rapidStreak - 1, 4);
        return TimeSpan.FromSeconds(Math.Min(60, 5 * (1 << exponent)));
    }
}
