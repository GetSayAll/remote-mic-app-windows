/// 同一虚拟键盘的所有报告提交串行化（2026-12-14 客户现场）。
///
/// 语音按住/松开、动作注入（D2 × UIPI）与锁屏恢复的补发分布在不同线程上；
/// 并发调用 SubmitKeyboard 会让 HID 报告交错，极端情况下以"按下"收尾，
/// 留下粘住的 Alt（之后键盘字母全部变成 Alt 组合，按 A 触发微信截图）。
/// 所有提交统一经过本闸门；闸门只包住一次提交，不覆盖会话等待。
internal sealed class SubmitGate
{
    readonly object gate = new();

    public void Run(System.Action submit)
    {
        lock (gate) submit();
    }
}
