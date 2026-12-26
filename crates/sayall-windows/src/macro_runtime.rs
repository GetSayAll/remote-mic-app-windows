//! 组合动作执行器（对齐 mac `MacroRuntime` + `RemoteMicMacroExecutor`）。
//!
//! 语义：顺序执行、单步超时（`min(步设, 整宏剩余)`）、首个失败即停、
//! 同宏重入拒绝、嵌套 ≤8 层 + 循环拦截、**启动时宏库快照**（运行中被改的
//! 引用不影响本次执行）、取消传播、`Unknown` 是独立终态（请求已发送但
//! 第三方 App 结果不可确认，不谎报成功）。
//!
//! 平台步骤经 [`MacroStepper`] 注入、时间经 [`MacroClock`] 注入，运行循环
//! 不直接触碰系统（单测用记录型假实现，不碰真实输入/窗口）。

use sayall_core::macros::{
    default_overall_timeout_ms, effective_repeat_count, latest_definition, validate_definition,
    ApplicationWaitState, MacroAction, MacroChord, MacroDefinition, MacroLibraryDocument,
    MacroModifier, MacroStep, MAX_NESTED_DEPTH,
};
use sayall_core::ScriptAuthorization;
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

/// 单步执行结果（平台层返回；运行循环据此决定继续/停止/降级终态）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepOutcome {
    /// 步骤完成且结果可确认。
    Done,
    /// 请求已受理/已发送，第三方 App 内的结果无法确认（不谎报成功）。
    Unknown,
    /// 依赖缺失（应用未安装、聚焦档案缺失、被引用动作缺失等）。
    MissingDependency,
    /// 权限不足（目标不可访问等）。
    PermissionDenied,
    /// 执行失败。
    Failed,
}

/// 整宏终态（对齐 Mac status；`Unknown` 单列，不混入 Completed）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MacroTerminalResult {
    Completed,
    CompletedWithUnknownResult,
    StepFailed,
    MissingDependency,
    PermissionDenied,
    TimedOut,
    Cancelled,
    InvalidMacro,
    NestedTooDeep,
    CycleDetected,
}

impl MacroTerminalResult {
    /// 稳定 token（结构化日志与 IPC 用）。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::CompletedWithUnknownResult => "completed_with_unknown_result",
            Self::StepFailed => "step_failed",
            Self::MissingDependency => "missing_dependency",
            Self::PermissionDenied => "permission_denied",
            Self::TimedOut => "timed_out",
            Self::Cancelled => "cancelled",
            Self::InvalidMacro => "invalid_macro",
            Self::NestedTooDeep => "nested_too_deep",
            Self::CycleDetected => "cycle_detected",
        }
    }

    /// 是否属于"正常结束"（用于 UI 状态与重试判断）。
    pub fn is_success(self) -> bool {
        matches!(self, Self::Completed | Self::CompletedWithUnknownResult)
    }
}

/// 单步报告（参数只留 action 名与结果，不含目标/网址/按键——脱敏红线）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroStepReport {
    pub index: usize,
    pub step_id: String,
    pub action: &'static str,
    pub outcome: StepOutcome,
    pub elapsed_ms: u64,
    /// 第几遍执行（1 起；循环执行时同一步骤每遍各有一条记录）。
    pub iteration: u32,
    /// 脚本步骤本次执行的退出码与输出（只在内存报告里；不写日志、宏定义或导出文件）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script_result: Option<MacroScriptResult>,
}

/// 本机脚本单次执行结果（对齐 Mac `MacroScriptExecutionResult`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroScriptResult {
    pub exit_code: i32,
    pub output: String,
    pub output_truncated: bool,
}

/// 本机脚本执行结果（平台 stepper 返回；输出只留在内存报告中）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptOutcome {
    Completed {
        exit_code: i32,
        output: String,
        output_truncated: bool,
    },
    /// 未启用本机脚本或当前内容未授权。
    Unauthorized,
    /// 超过步骤/整组超时。
    TimedOut,
    /// 运行中被取消。
    Cancelled,
    /// 无法启动（解释器缺失、临时文件或进程创建失败等）。
    LaunchFailed,
}

/// 一次执行的完整报告。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroRunReport {
    pub macro_id: String,
    pub result: MacroTerminalResult,
    pub elapsed_ms: u64,
    pub steps: Vec<MacroStepReport>,
    /// 可选的稳定原因码（如 `script_not_authorized` / `script_exit_nonzero`），供界面文案映射。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// 平台步骤执行接口（生产实现见 [`WindowsMacroStepper`]；测试用记录型假实现）。
///
/// `timeout_ms` 是运行循环算好的**有效超时**（已按整宏剩余收敛）；实现
/// 必须把它当作整步预算上界（阻塞操作有界等待），不得永久阻塞。
pub trait MacroStepper: Send {
    fn open_application(&mut self, target: &str, timeout_ms: u64) -> StepOutcome;
    fn wait_for_application(
        &mut self,
        target: &str,
        state: ApplicationWaitState,
        timeout_ms: u64,
    ) -> StepOutcome;
    fn send_shortcut(&mut self, chord: &MacroChord) -> StepOutcome;
    /// 启动系统应用切换器会话（组合动作里的 Alt+Tab）。
    ///
    /// 会话由按键映射引擎持有；平台实现只负责把启动请求送达引擎。
    /// 默认实现用于不支持该能力的平台/测试替身。
    fn start_app_switcher(&mut self) -> StepOutcome {
        StepOutcome::Unknown
    }
    fn focus_input(&mut self, target: &str, timeout_ms: u64) -> StepOutcome;
    /// 聚焦当前前台应用的输入框（不切换应用）；`timeout_ms` 为等待聚焦完成的预算。
    fn focus_frontmost(&mut self, timeout_ms: u64) -> StepOutcome;
    fn open_url(&mut self, url: &str) -> StepOutcome;
    /// 运行本机脚本步骤（需已授权；`timeout_ms` 为运行循环算好的有效超时）。
    ///
    /// 默认实现不支持脚本（非 Windows / 测试替身）：返回启动失败，不谎报成功。
    fn run_script(
        &mut self,
        _step: &MacroStep,
        _timeout_ms: u64,
        _cancel: &AtomicBool,
    ) -> ScriptOutcome {
        ScriptOutcome::LaunchFailed
    }
}

/// 每次执行构造一个新 stepper（不跨执行共享平台句柄内部状态）。
pub trait MacroStepperSource: Send + Sync {
    fn create(&self) -> Box<dyn MacroStepper>;
}

/// 单调时钟（毫秒）。测试注入假时钟，不睡眠。
pub trait MacroClock: Send + Sync {
    fn now_ms(&self) -> u64;
}

/// 生产时钟：进程内单调（origin 取构造时刻）。
pub struct InstantClock {
    origin: Instant,
}

impl InstantClock {
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl Default for InstantClock {
    fn default() -> Self {
        Self::new()
    }
}

impl MacroClock for InstantClock {
    fn now_ms(&self) -> u64 {
        self.origin.elapsed().as_millis() as u64
    }
}

/// 运行循环（纯逻辑）：顺序执行定义里的步骤并汇总终态。
///
/// - `library`：**启动时快照**（嵌套解析只用它，运行中被保存的新版本不影响本次）；
/// - `ancestry`：当前嵌套链（含自身 macro_id），用于循环拦截与深度上限；
/// - 返回终态为 `Completed*` 之外的类型时，父层按同一终态向上传播。
#[allow(clippy::too_many_arguments)]
pub fn execute_macro(
    definition: &MacroDefinition,
    library: &[MacroDefinition],
    stepper: &mut dyn MacroStepper,
    clock: &dyn MacroClock,
    cancel: &AtomicBool,
    overall_timeout_ms: u64,
    started_ms: u64,
    ancestry: &mut Vec<String>,
) -> MacroRunReport {
    let deadline = started_ms.saturating_add(overall_timeout_ms);
    let mut steps: Vec<MacroStepReport> = Vec::new();
    let mut unknown_seen = false;
    let mut nested_missing_dependency = false;
    let repeat_count = effective_repeat_count(definition.repeat_count);
    let finish = |result: MacroTerminalResult,
                  steps: Vec<MacroStepReport>,
                  detail: Option<String>|
     -> MacroRunReport {
        MacroRunReport {
            macro_id: definition.macro_id.clone(),
            result,
            elapsed_ms: clock.now_ms().saturating_sub(started_ms),
            steps,
            detail,
        }
    };

    for iteration in 1..=repeat_count {
        for (index, step) in definition.steps.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return finish(MacroTerminalResult::Cancelled, steps, None);
            }
            let now = clock.now_ms();
            if now >= deadline {
                return finish(MacroTerminalResult::TimedOut, steps, None);
            }
            let step_timeout =
                sayall_core::effective_step_timeout(step, deadline.saturating_sub(now));
            let step_started = clock.now_ms();
            let step_run = run_step(
                step,
                library,
                stepper,
                clock,
                cancel,
                step_timeout,
                ancestry,
            );
            let (outcome, script_result, detail) = match step_run {
                StepRun::Outcome {
                    outcome,
                    script_result,
                    detail,
                } => (outcome, script_result, detail),
                StepRun::Terminal {
                    terminal,
                    action,
                    script_result,
                    detail,
                } => {
                    steps.push(MacroStepReport {
                        index,
                        step_id: step.step_id.clone(),
                        action,
                        outcome: StepOutcome::Failed,
                        elapsed_ms: clock.now_ms().saturating_sub(step_started),
                        iteration,
                        script_result,
                    });
                    return finish(terminal, steps, detail);
                }
            };
            steps.push(MacroStepReport {
                index,
                step_id: step.step_id.clone(),
                action: step.action.as_str(),
                outcome,
                elapsed_ms: clock.now_ms().saturating_sub(step_started),
                iteration,
                script_result,
            });
            match outcome {
                StepOutcome::Done => {}
                StepOutcome::Unknown => unknown_seen = true,
                StepOutcome::MissingDependency => {
                    // 嵌套动作缺依赖**不阻断后续步骤**（2026-10-19 现场：父动作里两个
                    // 「执行已有组合动作」，第一个子动作的 focus_input 没有学习档案 ⇒
                    // 整个父动作停在第一步，用户看到"只执行了一个"）。终态仍如实报
                    // missing_dependency，但后面的步骤继续跑完，报告里逐步可见。
                    if step.action == MacroAction::RunMacro {
                        nested_missing_dependency = true;
                    } else {
                        return finish(MacroTerminalResult::MissingDependency, steps, detail);
                    }
                }
                StepOutcome::PermissionDenied => {
                    return finish(MacroTerminalResult::PermissionDenied, steps, detail)
                }
                StepOutcome::Failed => {
                    return finish(MacroTerminalResult::StepFailed, steps, detail)
                }
            }
            // 取消在步骤边界生效：当前步骤返回后若取消标志已置位，必须如实报告
            // Cancelled，而不是把最后一步的成功当成 Completed。单步宏尤其明显，
            // 且这一步必须放在失败终态之后，保留原有失败诊断的优先级。
            if cancel.load(Ordering::Relaxed) {
                return finish(MacroTerminalResult::Cancelled, steps, None);
            }
        }
    }
    finish(
        if nested_missing_dependency {
            MacroTerminalResult::MissingDependency
        } else if unknown_seen {
            MacroTerminalResult::CompletedWithUnknownResult
        } else {
            MacroTerminalResult::Completed
        },
        steps,
        None,
    )
}

/// 单步执行结果：正常 outcome（可携带脚本结果与稳定原因码），或直接携带整宏终态。
enum StepRun {
    Outcome {
        outcome: StepOutcome,
        script_result: Option<MacroScriptResult>,
        detail: Option<String>,
    },
    Terminal {
        terminal: MacroTerminalResult,
        action: &'static str,
        script_result: Option<MacroScriptResult>,
        detail: Option<String>,
    },
}

impl StepRun {
    fn outcome(outcome: StepOutcome) -> Self {
        Self::Outcome {
            outcome,
            script_result: None,
            detail: None,
        }
    }
}

/// 组合动作里的 Alt+Tab 不是一次性按键：启动应用切换器会话。
/// 只认单独的 Alt 修饰键 + Tab（左右 Alt 在 MacroModifier 里都归为 alt）。
fn is_app_switcher_chord(chord: &MacroChord) -> bool {
    chord.modifiers.len() == 1
        && chord.modifiers[0] == MacroModifier::Alt
        && chord.key.eq_ignore_ascii_case("tab")
}

#[allow(clippy::too_many_arguments)]
fn run_step(
    step: &MacroStep,
    library: &[MacroDefinition],
    stepper: &mut dyn MacroStepper,
    clock: &dyn MacroClock,
    cancel: &AtomicBool,
    step_timeout_ms: u64,
    ancestry: &mut Vec<String>,
) -> StepRun {
    let parameters = &step.parameters;
    match step.action {
        MacroAction::OpenApplication => StepRun::outcome(stepper.open_application(
            parameters.target.as_deref().unwrap_or_default(),
            step_timeout_ms,
        )),
        MacroAction::WaitForApplication => StepRun::outcome(
            stepper.wait_for_application(
                parameters.target.as_deref().unwrap_or_default(),
                parameters
                    .state
                    .unwrap_or(ApplicationWaitState::VisibleWindow),
                step_timeout_ms,
            ),
        ),
        MacroAction::SendShortcut => StepRun::outcome(match &parameters.chord {
            Some(chord) if is_app_switcher_chord(chord) => stepper.start_app_switcher(),
            Some(chord) => stepper.send_shortcut(chord),
            // 校验层已保证 chord 存在；损坏配置防御。
            None => StepOutcome::Failed,
        }),
        MacroAction::FocusInput => StepRun::outcome(stepper.focus_input(
            parameters.target.as_deref().unwrap_or_default(),
            step_timeout_ms,
        )),
        MacroAction::FocusFrontmost => StepRun::outcome(stepper.focus_frontmost(step_timeout_ms)),
        MacroAction::SystemAction => StepRun::outcome(match &parameters.chord {
            Some(chord) if is_app_switcher_chord(chord) => stepper.start_app_switcher(),
            Some(chord) => stepper.send_shortcut(chord),
            None => StepOutcome::Failed,
        }),
        MacroAction::OpenUrl => StepRun::outcome(match parameters.url.as_deref() {
            Some(url) => stepper.open_url(url),
            None => StepOutcome::Failed,
        }),
        MacroAction::RunMacro => run_nested(
            parameters.nested_macro_id.as_deref().unwrap_or_default(),
            library,
            stepper,
            clock,
            cancel,
            step_timeout_ms,
            ancestry,
        ),
        MacroAction::RunPowerShellScript | MacroAction::RunBatchScript => {
            match stepper.run_script(step, step_timeout_ms, cancel) {
                ScriptOutcome::Completed {
                    exit_code,
                    output,
                    output_truncated,
                } => {
                    let result = MacroScriptResult {
                        exit_code,
                        output,
                        output_truncated,
                    };
                    if exit_code == 0 {
                        StepRun::Outcome {
                            outcome: StepOutcome::Done,
                            script_result: Some(result),
                            detail: None,
                        }
                    } else {
                        StepRun::Outcome {
                            outcome: StepOutcome::Failed,
                            script_result: Some(result),
                            detail: Some("script_exit_nonzero".to_owned()),
                        }
                    }
                }
                ScriptOutcome::Unauthorized => StepRun::Outcome {
                    outcome: StepOutcome::PermissionDenied,
                    script_result: None,
                    detail: Some("script_not_authorized".to_owned()),
                },
                ScriptOutcome::TimedOut => StepRun::Terminal {
                    terminal: MacroTerminalResult::TimedOut,
                    action: step.action.as_str(),
                    script_result: None,
                    detail: Some("script_timed_out".to_owned()),
                },
                ScriptOutcome::Cancelled => StepRun::Terminal {
                    terminal: MacroTerminalResult::Cancelled,
                    action: step.action.as_str(),
                    script_result: None,
                    detail: Some("script_cancelled".to_owned()),
                },
                ScriptOutcome::LaunchFailed => StepRun::Outcome {
                    outcome: StepOutcome::Failed,
                    script_result: None,
                    detail: Some("script_launch_failed".to_owned()),
                },
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_nested(
    nested_id: &str,
    library: &[MacroDefinition],
    stepper: &mut dyn MacroStepper,
    clock: &dyn MacroClock,
    cancel: &AtomicBool,
    step_timeout_ms: u64,
    ancestry: &mut Vec<String>,
) -> StepRun {
    let action = MacroAction::RunMacro.as_str();
    // 循环拦截（运行期防线；保存期已查过一次，这里兜底损坏的导入数据）。
    if ancestry.iter().any(|id| id == nested_id) {
        return StepRun::Terminal {
            terminal: MacroTerminalResult::CycleDetected,
            action,
            script_result: None,
            detail: None,
        };
    }
    if ancestry.len() >= MAX_NESTED_DEPTH {
        return StepRun::Terminal {
            terminal: MacroTerminalResult::NestedTooDeep,
            action,
            script_result: None,
            detail: None,
        };
    }
    let Some(nested) = latest_definition(library, nested_id) else {
        return StepRun::outcome(StepOutcome::MissingDependency);
    };
    let nested = nested.clone();
    ancestry.push(nested_id.to_owned());
    let started = clock.now_ms();
    let report = execute_macro(
        &nested,
        library,
        stepper,
        clock,
        cancel,
        step_timeout_ms,
        started,
        ancestry,
    );
    ancestry.pop();
    let result = report.result;
    let detail = report.detail;
    match result {
        MacroTerminalResult::Completed => StepRun::outcome(StepOutcome::Done),
        MacroTerminalResult::CompletedWithUnknownResult => StepRun::outcome(StepOutcome::Unknown),
        MacroTerminalResult::MissingDependency => StepRun::outcome(StepOutcome::MissingDependency),
        MacroTerminalResult::PermissionDenied => StepRun::Outcome {
            outcome: StepOutcome::PermissionDenied,
            script_result: None,
            detail,
        },
        MacroTerminalResult::StepFailed => StepRun::Outcome {
            outcome: StepOutcome::Failed,
            script_result: None,
            detail,
        },
        // 超时/取消/深度/循环：按同终态整体中止（不再降级为普通步骤失败）。
        terminal => StepRun::Terminal {
            terminal,
            action,
            script_result: None,
            detail,
        },
    }
}

/// UI 轮询用的运行状态（`running` 与最近一次报告）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroRunStatus {
    pub running: bool,
    pub report: Option<MacroRunReport>,
}

/// 启动失败原因（IPC 层映射到用户文案）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacroStartError {
    /// 该动作正在执行（同宏重入拒绝）。
    AlreadyRunning,
    /// 库里没有这个动作。
    NotFound,
    /// 定义校验不通过（携带 issue codes）。
    Invalid(Vec<String>),
}

impl MacroStartError {
    pub fn code(&self) -> String {
        match self {
            Self::AlreadyRunning => "already_running".to_owned(),
            Self::NotFound => "not_found".to_owned(),
            Self::Invalid(codes) => format!("invalid:{}", codes.join(",")),
        }
    }
}

/// 组合动作运行时：持有宏库快照、执行互斥与最近报告。
pub struct MacroRuntime {
    library: Arc<RwLock<MacroLibraryDocument>>,
    running: Arc<Mutex<BTreeMap<String, Arc<AtomicBool>>>>,
    reports: Arc<Mutex<BTreeMap<String, MacroRunReport>>>,
    stepper_source: Arc<dyn MacroStepperSource>,
}

impl MacroRuntime {
    pub fn new(stepper_source: Arc<dyn MacroStepperSource>) -> Self {
        Self {
            library: Arc::new(RwLock::new(MacroLibraryDocument::default())),
            running: Arc::new(Mutex::new(BTreeMap::new())),
            reports: Arc::new(Mutex::new(BTreeMap::new())),
            stepper_source,
        }
    }

    /// 应用层在加载/保存组合动作后同步（引擎与执行器都读这份内存快照）。
    pub fn set_library(&self, document: MacroLibraryDocument) {
        *self
            .library
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = document;
    }

    pub fn library(&self) -> MacroLibraryDocument {
        self.library
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn is_running(&self, macro_id: &str) -> bool {
        self.running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains_key(macro_id)
    }

    pub fn last_report(&self, macro_id: &str) -> Option<MacroRunReport> {
        self.reports
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(macro_id)
            .cloned()
    }

    /// UI 轮询用：运行中标志 + 最近一次报告。
    pub fn run_status(&self, macro_id: &str) -> MacroRunStatus {
        MacroRunStatus {
            running: self.is_running(macro_id),
            report: self.last_report(macro_id),
        }
    }

    /// 按库里**最新已保存版本**执行（对齐 Mac：编辑后引用自动生效）。
    pub fn start(&self, macro_id: &str) -> Result<(), MacroStartError> {
        let library = self.library();
        let Some(definition) = latest_definition(&library.definitions, macro_id) else {
            return Err(MacroStartError::NotFound);
        };
        let definition = definition.clone();
        self.start_definition(definition)
    }

    /// 执行一条给定定义（测试动作 / 测试这步走这条；`macro_id` 参与重入互斥，
    /// 测试运行建议使用独立 id，避免与真实绑定互相阻塞）。
    pub fn start_definition(&self, definition: MacroDefinition) -> Result<(), MacroStartError> {
        if let Err(issues) = validate_definition(&definition) {
            return Err(MacroStartError::Invalid(
                issues.iter().map(|issue| issue.code()).collect(),
            ));
        }
        let macro_id = definition.macro_id.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut running = self
                .running
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if running.contains_key(&macro_id) {
                return Err(MacroStartError::AlreadyRunning);
            }
            running.insert(macro_id.clone(), Arc::clone(&cancel));
        }
        // 启动时快照：嵌套解析只用它。
        let library_snapshot = self.library().definitions;
        let stepper_source = Arc::clone(&self.stepper_source);
        let running = Arc::clone(&self.running);
        let reports = Arc::clone(&self.reports);
        // 整组默认超时随循环次数放宽（60s × 遍数，封顶 300s，对齐 Mac）。
        let overall_timeout_ms = default_overall_timeout_ms(definition.repeat_count);
        let thread_macro_id = macro_id.clone();
        let spawned = std::thread::Builder::new()
            .name(MACRO_RUN_THREAD_NAME.to_owned())
            .spawn(move || {
                let started = InstantClock::new();
                let started_ms = started.now_ms();
                let mut stepper = stepper_source.create();
                let mut ancestry = vec![thread_macro_id.clone()];
                let report = execute_macro(
                    &definition,
                    &library_snapshot,
                    stepper.as_mut(),
                    &started,
                    &cancel,
                    overall_timeout_ms,
                    started_ms,
                    &mut ancestry,
                );
                log_run_report(&report);
                if let Ok(mut reports) = reports.lock() {
                    reports.insert(thread_macro_id.clone(), report);
                }
                if let Ok(mut running) = running.lock() {
                    running.remove(&thread_macro_id);
                }
            });
        if spawned.is_err() {
            if let Ok(mut running) = self.running.lock() {
                running.remove(&macro_id);
            }
            return Err(MacroStartError::AlreadyRunning);
        }
        Ok(())
    }

    /// 取消一次执行（有界：等待当前步骤自身上界，不强行中止系统调用）。
    pub fn cancel(&self, macro_id: &str) -> bool {
        let running = self
            .running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match running.get(macro_id) {
            Some(flag) => {
                flag.store(true, Ordering::Relaxed);
                true
            }
            None => false,
        }
    }

    /// 退出/卸载路径：请求全部取消（幂等）。
    pub fn cancel_all(&self) {
        let running = self
            .running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for flag in running.values() {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

/// 执行线程名（日志与线程列表可辨认）。
pub const MACRO_RUN_THREAD_NAME: &str = "sayall-macro";

/// 结构化日志：受理不需要在这里记（引擎侧记 `map_macro`），这里记步骤与终态。
/// 只含 macro_id / step 序号 / action 名 / 结果 / 耗时——不含目标、网址与按键。
fn log_run_report(report: &MacroRunReport) {
    for step in &report.steps {
        crate::ble::gatt_note(format!(
            "map_macro_step macro_id={} iteration={} step={} action={} terminal_result={} elapsed_ms={}",
            report.macro_id,
            step.iteration,
            step.index,
            step.action,
            outcome_token(step.outcome),
            step.elapsed_ms
        ));
    }
    crate::ble::gatt_note(format!(
        "map_macro_terminal macro_id={} terminal_result={} steps={} elapsed_ms={}",
        report.macro_id,
        report.result.as_str(),
        report.steps.len(),
        report.elapsed_ms
    ));
}

fn outcome_token(outcome: StepOutcome) -> &'static str {
    match outcome {
        StepOutcome::Done => "passed",
        StepOutcome::Unknown => "unknown",
        StepOutcome::MissingDependency => "missing_dependency",
        StepOutcome::PermissionDenied => "permission_denied",
        StepOutcome::Failed => "failed",
    }
}

// ===== 组合键双向转换（语义键名 ↔ KeyCode）=====

/// 语义键名 → `KeyCode`（`MacroChord` 执行侧）。
pub fn macro_key_to_key_code(name: &str) -> Option<crate::send_input::KeyCode> {
    use crate::send_input::KeyCode as K;
    let lower = name.to_ascii_lowercase();
    Some(match lower.as_str() {
        "return" | "enter" => K::Enter,
        "escape" | "esc" => K::Escape,
        "space" => K::Space,
        "tab" => K::Tab,
        "backspace" => K::Backspace,
        "delete" => K::Delete,
        "insert" => K::Insert,
        "home" => K::Home,
        "end" => K::End,
        "pageup" => K::PageUp,
        "pagedown" => K::PageDown,
        "left" => K::Left,
        "right" => K::Right,
        "up" => K::Up,
        "down" => K::Down,
        "apps" => K::Apps,
        "volume_mute" => K::VolumeMute,
        "volume_up" => K::VolumeUp,
        "volume_down" => K::VolumeDown,
        "media_prev" => K::MediaPrev,
        "media_next" => K::MediaNext,
        "media_play_pause" => K::MediaPlayPause,
        ";" => K::Oem1,
        "=" => K::OemPlus,
        "," => K::OemComma,
        "-" => K::OemMinus,
        "." => K::OemPeriod,
        "/" => K::Oem2,
        "`" => K::Oem3,
        "[" => K::Oem4,
        "\\" => K::Oem5,
        "]" => K::Oem6,
        "'" => K::Oem7,
        "numpad0" => K::Numpad0,
        "numpad1" => K::Numpad1,
        "numpad2" => K::Numpad2,
        "numpad3" => K::Numpad3,
        "numpad4" => K::Numpad4,
        "numpad5" => K::Numpad5,
        "numpad6" => K::Numpad6,
        "numpad7" => K::Numpad7,
        "numpad8" => K::Numpad8,
        "numpad9" => K::Numpad9,
        "numpad_multiply" => K::NumpadMultiply,
        "numpad_add" => K::NumpadAdd,
        "numpad_subtract" => K::NumpadSubtract,
        "numpad_decimal" => K::NumpadDecimal,
        "numpad_divide" => K::NumpadDivide,
        "numlock" => K::NumLock,
        _ => {
            let mut chars = lower.chars();
            let first = chars.next()?;
            if chars.next().is_some() {
                // 多字符且非命名键：仅 f1..f12 / 单字母 / 单数字。
                if let Some(rest) = lower.strip_prefix('f') {
                    return match rest {
                        "1" => Some(K::F1),
                        "2" => Some(K::F2),
                        "3" => Some(K::F3),
                        "4" => Some(K::F4),
                        "5" => Some(K::F5),
                        "6" => Some(K::F6),
                        "7" => Some(K::F7),
                        "8" => Some(K::F8),
                        "9" => Some(K::F9),
                        "10" => Some(K::F10),
                        "11" => Some(K::F11),
                        "12" => Some(K::F12),
                        _ => None,
                    };
                }
                return None;
            }
            match first {
                'a'..='z' => {
                    // 单字母键：按大写变体映射（KeyCode::A..Z）。
                    return macro_key_to_key_code_letter(first);
                }
                '0'..='9' => {
                    return Some(match first {
                        '0' => K::Digit0,
                        '1' => K::Digit1,
                        '2' => K::Digit2,
                        '3' => K::Digit3,
                        '4' => K::Digit4,
                        '5' => K::Digit5,
                        '6' => K::Digit6,
                        '7' => K::Digit7,
                        '8' => K::Digit8,
                        _ => K::Digit9,
                    });
                }
                _ => return None,
            }
        }
    })
}

fn macro_key_to_key_code_letter(letter: char) -> Option<crate::send_input::KeyCode> {
    use crate::send_input::KeyCode as K;
    Some(match letter {
        'a' => K::A,
        'b' => K::B,
        'c' => K::C,
        'd' => K::D,
        'e' => K::E,
        'f' => K::F,
        'g' => K::G,
        'h' => K::H,
        'i' => K::I,
        'j' => K::J,
        'k' => K::K,
        'l' => K::L,
        'm' => K::M,
        'n' => K::N,
        'o' => K::O,
        'p' => K::P,
        'q' => K::Q,
        'r' => K::R,
        's' => K::S,
        't' => K::T,
        'u' => K::U,
        'v' => K::V,
        'w' => K::W,
        'x' => K::X,
        'y' => K::Y,
        'z' => K::Z,
        _ => return None,
    })
}

/// `KeyCode` → 语义键名（录入侧：把捕获到的 `KeyChord` 存成 `MacroChord`）。
pub fn key_code_to_macro_key(key: &crate::send_input::KeyCode) -> Option<String> {
    use crate::send_input::KeyCode as K;
    let name = match key {
        K::Enter => "return",
        K::Escape => "escape",
        K::Space => "space",
        K::Tab => "tab",
        K::Backspace => "backspace",
        K::Delete => "delete",
        K::Insert => "insert",
        K::Home => "home",
        K::End => "end",
        K::PageUp => "pageup",
        K::PageDown => "pagedown",
        K::Left => "left",
        K::Right => "right",
        K::Up => "up",
        K::Down => "down",
        K::Apps => "apps",
        K::VolumeMute => "volume_mute",
        K::VolumeUp => "volume_up",
        K::VolumeDown => "volume_down",
        K::MediaPrev => "media_prev",
        K::MediaNext => "media_next",
        K::MediaPlayPause => "media_play_pause",
        K::Oem1 => ";",
        K::OemPlus => "=",
        K::OemComma => ",",
        K::OemMinus => "-",
        K::OemPeriod => ".",
        K::Oem2 => "/",
        K::Oem3 => "`",
        K::Oem4 => "[",
        K::Oem5 => "\\",
        K::Oem6 => "]",
        K::Oem7 => "'",
        K::Numpad0 => "numpad0",
        K::Numpad1 => "numpad1",
        K::Numpad2 => "numpad2",
        K::Numpad3 => "numpad3",
        K::Numpad4 => "numpad4",
        K::Numpad5 => "numpad5",
        K::Numpad6 => "numpad6",
        K::Numpad7 => "numpad7",
        K::Numpad8 => "numpad8",
        K::Numpad9 => "numpad9",
        K::NumpadMultiply => "numpad_multiply",
        K::NumpadAdd => "numpad_add",
        K::NumpadSubtract => "numpad_subtract",
        K::NumpadDecimal => "numpad_decimal",
        K::NumpadDivide => "numpad_divide",
        K::NumLock => "numlock",
        K::Oem102 => "\\",
        K::A => "a",
        K::B => "b",
        K::C => "c",
        K::D => "d",
        K::E => "e",
        K::F => "f",
        K::G => "g",
        K::H => "h",
        K::I => "i",
        K::J => "j",
        K::K => "k",
        K::L => "l",
        K::M => "m",
        K::N => "n",
        K::O => "o",
        K::P => "p",
        K::Q => "q",
        K::R => "r",
        K::S => "s",
        K::T => "t",
        K::U => "u",
        K::V => "v",
        K::W => "w",
        K::X => "x",
        K::Y => "y",
        K::Z => "z",
        K::Digit0 => "0",
        K::Digit1 => "1",
        K::Digit2 => "2",
        K::Digit3 => "3",
        K::Digit4 => "4",
        K::Digit5 => "5",
        K::Digit6 => "6",
        K::Digit7 => "7",
        K::Digit8 => "8",
        K::Digit9 => "9",
        K::F1 => "f1",
        K::F2 => "f2",
        K::F3 => "f3",
        K::F4 => "f4",
        K::F5 => "f5",
        K::F6 => "f6",
        K::F7 => "f7",
        K::F8 => "f8",
        K::F9 => "f9",
        K::F10 => "f10",
        K::F11 => "f11",
        K::F12 => "f12",
        // 修饰键与其余键不作为主键（录制侧只允许非修饰主键）。
        _ => return None,
    };
    Some(name.to_owned())
}

/// 修饰键 `KeyCode` → `MacroModifier`。
pub fn key_code_to_macro_modifier(key: &crate::send_input::KeyCode) -> Option<MacroModifier> {
    use crate::send_input::KeyCode as K;
    Some(match key {
        K::Control | K::LeftControl | K::RightControl => MacroModifier::Control,
        K::Alt | K::LeftAlt | K::RightAlt => MacroModifier::Alt,
        K::Shift | K::LeftShift | K::RightShift => MacroModifier::Shift,
        K::LeftWindows | K::RightWindows => MacroModifier::Win,
        _ => return None,
    })
}

/// 捕获到的 `KeyChord`（录入侧产物）→ `MacroChord`。
///
/// 规则：主键取唯一非修饰键；修饰键按 `MacroModifier::DISPLAY_ORDER` 去重排序；
/// 没有主键或主键不可映射时返回 `None`（录入侧拒绝保存）。
pub fn key_chord_to_macro_chord(chord: &crate::send_input::KeyChord) -> Option<MacroChord> {
    let mut key = None;
    let mut modifiers: Vec<MacroModifier> = Vec::new();
    for code in &chord.keys {
        if let Some(modifier) = key_code_to_macro_modifier(code) {
            if !modifiers.contains(&modifier) {
                modifiers.push(modifier);
            }
            continue;
        }
        if key.is_some() {
            // 多个非修饰键：不是合法组合键形态。
            return None;
        }
        key = Some(key_code_to_macro_key(code)?);
    }
    let key = key?;
    modifiers.sort_by_key(|modifier| {
        MacroModifier::DISPLAY_ORDER
            .iter()
            .position(|candidate| candidate == modifier)
            .unwrap_or(usize::MAX)
    });
    Some(MacroChord { modifiers, key })
}

/// `MacroChord` → 执行侧 `KeyChord`（修饰键在前、主键在后；无法映射返回 `None`）。
pub fn macro_chord_to_key_chord(chord: &MacroChord) -> Option<crate::send_input::KeyChord> {
    use crate::send_input::KeyCode as K;
    let mut keys = Vec::new();
    for modifier in &chord.modifiers {
        keys.push(match modifier {
            MacroModifier::Control => K::LeftControl,
            MacroModifier::Alt => K::LeftAlt,
            MacroModifier::Shift => K::LeftShift,
            MacroModifier::Win => K::LeftWindows,
        });
    }
    keys.push(macro_key_to_key_code(&chord.key)?);
    Some(crate::send_input::KeyChord { keys })
}

// ===== 生产执行器（Windows 平台层）=====

/// 生产 stepper 来源：持有注入器与聚焦档案读取闭包。
///
/// 聚焦档案由平台层维护（与按键映射热加载同源，见 `platform.rs` 的
/// `set_button_mappings` 镜像），这里只读。
#[cfg(windows)]
pub struct WindowsMacroStepperSource {
    injector: Arc<dyn crate::button_mapping::MappingInjector>,
    focus_profiles: Arc<dyn Fn(&str) -> Option<crate::focus::AppFocusProfile> + Send + Sync>,
    script_authorization: Arc<ScriptAuthorization>,
}

#[cfg(windows)]
impl WindowsMacroStepperSource {
    pub fn new(
        injector: Arc<dyn crate::button_mapping::MappingInjector>,
        focus_profiles: Arc<dyn Fn(&str) -> Option<crate::focus::AppFocusProfile> + Send + Sync>,
        script_authorization: Arc<ScriptAuthorization>,
    ) -> Self {
        Self {
            injector,
            focus_profiles,
            script_authorization,
        }
    }
}

#[cfg(windows)]
impl MacroStepperSource for WindowsMacroStepperSource {
    fn create(&self) -> Box<dyn MacroStepper> {
        Box::new(WindowsMacroStepper {
            injector: Arc::clone(&self.injector),
            focus_profiles: Arc::clone(&self.focus_profiles),
            script_authorization: Arc::clone(&self.script_authorization),
        })
    }
}

/// 生产 stepper：打开/激活应用、就绪轮询、SendInput 注入、UIA 聚焦、受限 URL 打开、本机脚本。
#[cfg(windows)]
pub struct WindowsMacroStepper {
    injector: Arc<dyn crate::button_mapping::MappingInjector>,
    focus_profiles: Arc<dyn Fn(&str) -> Option<crate::focus::AppFocusProfile> + Send + Sync>,
    script_authorization: Arc<ScriptAuthorization>,
}

/// 就绪轮询间隔（与 Mac 的 45×100ms 同款节奏）。
#[cfg(windows)]
const READINESS_POLL_INTERVAL_MS: u64 = 100;

/// `open_application` 超时后的判定（纯函数，便于单测）：
/// 进程确实存在 ⇒ `Unknown`（应用起来了、窗口没被观察到——UWP 常态，
/// 不得谎报成功也不得误报失败）；进程也不在 ⇒ `Failed`。
#[cfg(windows)]
fn open_application_timeout_outcome(process_running: bool) -> StepOutcome {
    if process_running {
        StepOutcome::Unknown
    } else {
        StepOutcome::Failed
    }
}

#[cfg(windows)]
impl WindowsMacroStepper {
    /// 有界等待：`predicate` 为真即返回 true，超时返回 false。
    fn wait_until(timeout_ms: u64, mut predicate: impl FnMut() -> bool) -> bool {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
        loop {
            if predicate() {
                return true;
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(READINESS_POLL_INTERVAL_MS));
        }
    }

    /// 组合动作的「打开应用」收尾：确认目标处于前台，必要时补置前并在预算内等待。
    ///
    /// 慢冷启动的窗口可能晚于 `activate_or_launch` 的 3 秒置前预算（注释记录的
    /// 网易云音乐冷启动实测 4.2 秒）：`launch_app` 已按“预算内没看到窗口”返回，
    /// 之后这里等到可见窗口就结束；若不补置前，下一步「发送快捷键」会发给旧前台。
    /// 对齐 Mac：`openApplication` 等的是目标成为前台可见窗口。
    fn confirm_foreground(target: &str, budget: std::time::Duration) -> bool {
        let deadline = std::time::Instant::now() + budget;
        await_target_foreground(
            target,
            deadline,
            std::time::Instant::now,
            crate::app_launcher::target_is_foreground,
            |target| {
                let _ = crate::app_launcher::activate_existing_window(target);
            },
            std::thread::sleep,
        )
    }
}

/// 前台确认循环（纯逻辑，便于单测）：已在前台立即返回；否则激活已存在窗口并在
/// 预算内按 80ms 步长复查。绝不重新启动应用。
#[cfg(windows)]
fn await_target_foreground(
    target: &str,
    deadline: std::time::Instant,
    mut now: impl FnMut() -> std::time::Instant,
    mut is_foreground: impl FnMut(&str) -> bool,
    mut activate: impl FnMut(&str),
    mut sleep: impl FnMut(std::time::Duration),
) -> bool {
    let mut attempted = false;
    loop {
        if is_foreground(target) {
            return true;
        }
        if attempted && now() >= deadline {
            return false;
        }
        activate(target);
        attempted = true;
        if is_foreground(target) {
            return true;
        }
        if now() >= deadline {
            return false;
        }
        let remaining = deadline.saturating_duration_since(now());
        sleep(remaining.min(std::time::Duration::from_millis(80)));
    }
}

#[cfg(windows)]
impl MacroStepper for WindowsMacroStepper {
    fn open_application(&mut self, target: &str, timeout_ms: u64) -> StepOutcome {
        if let Err(_error) = self.injector.launch_app(target) {
            return StepOutcome::Failed;
        }
        // 启动已受理；等窗口出现（对齐 Mac openApplication 内部等 frontmostWindow）。
        // 判据不可用（未知目标）时按不可判定处理：不谎报就绪，也不误报失败。
        let wait_started = std::time::Instant::now();
        let mut known = true;
        let ready = Self::wait_until(timeout_ms, || {
            let readiness = crate::app_launcher::application_readiness(target);
            if !readiness.known {
                known = false;
                return true;
            }
            readiness.visible_window
        });
        if !known {
            crate::ble::gatt_note(
                "map_macro_step_detail action=open_application readiness=unresolvable_note=treated_as_done"
                    .to_owned(),
            );
            return StepOutcome::Done;
        }
        if ready {
            if crate::app_launcher::target_is_foreground(target) {
                return StepOutcome::Done;
            }
            let confirmed = Self::confirm_foreground(
                target,
                std::time::Duration::from_millis(timeout_ms).saturating_sub(wait_started.elapsed()),
            );
            crate::ble::gatt_note(format!(
                "map_macro_step_detail action=open_application foreground={} elapsed_ms={}",
                if confirmed {
                    "confirmed"
                } else {
                    "unconfirmed"
                },
                wait_started.elapsed().as_millis()
            ));
            return if confirmed {
                StepOutcome::Done
            } else {
                StepOutcome::Failed
            };
        }
        // 窗口没等到 ≠ 没打开：UWP / 打包应用（计算器、设置…）的窗口属于
        // ApplicationFrameHost.exe，按进程匹配窗口永远看不到（2026-10-15 现场：
        // 计算器已打开却被判失败、整条动作中止）。此时按进程存在报"结果不可确认"，
        // 后续步骤继续执行。
        let process_running = crate::app_launcher::application_readiness(target).running_process;
        if process_running {
            crate::ble::gatt_note(
                "map_macro_step_detail action=open_application readiness=process_running_window_not_observed"
                    .to_owned(),
            );
        }
        open_application_timeout_outcome(process_running)
    }

    fn wait_for_application(
        &mut self,
        target: &str,
        state: ApplicationWaitState,
        timeout_ms: u64,
    ) -> StepOutcome {
        let mut known = true;
        let satisfied = Self::wait_until(timeout_ms, || {
            let readiness = crate::app_launcher::application_readiness(target);
            if !readiness.known {
                known = false;
                return true;
            }
            match state {
                // 「App 已打开」= 进程存在（UWP 应用没有归属自己的窗口）。
                ApplicationWaitState::Running => readiness.running_process || readiness.running,
                ApplicationWaitState::VisibleWindow => readiness.visible_window,
            }
        });
        if !known {
            crate::ble::gatt_note(
                "map_macro_step_detail action=wait_for_application readiness=unresolvable_note=treated_as_done"
                    .to_owned(),
            );
            return StepOutcome::Done;
        }
        if satisfied {
            StepOutcome::Done
        } else {
            StepOutcome::Failed
        }
    }

    fn send_shortcut(&mut self, chord: &MacroChord) -> StepOutcome {
        let Some(key_chord) = macro_chord_to_key_chord(chord) else {
            return StepOutcome::Failed;
        };
        // 管理员窗口前台时 medium→high 的 SendInput 会被 UIPI 静默丢弃：
        // 与按键映射短路同一套回声校验 + SYSTEM 服务虚拟 HID 兜底。
        match crate::button_mapping::tap_with_service_fallback(
            self.injector.as_ref(),
            &key_chord,
            "macro_chord_service",
        ) {
            Ok(outcome) => {
                match outcome.delivery {
                    crate::button_mapping::TapDelivery::Echoed => {}
                    crate::button_mapping::TapDelivery::QueuedNoEcho => {
                        crate::ble::gatt_note(format!(
                            "map_macro_step_detail action=send_shortcut echo_delta=0 integrity={} hook_calls_total={}",
                            outcome.integrity, outcome.hook_calls_total
                        ));
                    }
                    crate::button_mapping::TapDelivery::ViaService => {
                        crate::ble::gatt_note(format!(
                            "map_macro_step_detail action=send_shortcut delivery=via_service echo_delta=0 integrity={} hook_calls_total={}",
                            outcome.integrity, outcome.hook_calls_total
                        ));
                    }
                    crate::button_mapping::TapDelivery::ServiceFailed(reason) => {
                        crate::ble::gatt_note(format!(
                            "map_macro_step_detail action=send_shortcut delivery=service_err reason={reason} integrity={} hook_calls_total={}",
                            outcome.integrity, outcome.hook_calls_total
                        ));
                    }
                }
                StepOutcome::Done
            }
            Err(_error) => StepOutcome::Failed,
        }
    }

    fn start_app_switcher(&mut self) -> StepOutcome {
        match self.injector.start_app_switcher() {
            Ok(()) => StepOutcome::Done,
            Err(_error) => StepOutcome::Failed,
        }
    }

    fn focus_frontmost(&mut self, timeout_ms: u64) -> StepOutcome {
        // 组合动作步骤：等聚焦任务结束再走下一步（对齐「聚焦输入」），
        // 避免后续「发送快捷键 / 运行脚本」抢在 UIA 聚焦完成之前执行。
        match self.injector.focus_frontmost_waiting(timeout_ms) {
            Ok(()) => StepOutcome::Done,
            Err(_error) => StepOutcome::Failed,
        }
    }

    fn focus_input(&mut self, target: &str, timeout_ms: u64) -> StepOutcome {
        let profile = (self.focus_profiles)(target);
        // 与按键页「打开应用 + 聚焦方式」走同一条生产实现：
        // 预设默认（Chrome/网易云快捷键、其余自动选择）和自定义档案都在这里生效。
        // None / OpenOnly 只打开或激活目标 App，不再视为缺少依赖。
        // 组合动作语义：等待聚焦任务结束（预算见 timeout_ms）再返回，避免下一步抢跑；
        // 注入/聚焦是否真的落在目标控件只能由目标 App 确认，故完成后的终态仍为 Unknown。
        match self
            .injector
            .launch_app_and_focus_waiting(target, profile.as_ref(), timeout_ms)
        {
            Ok(()) => StepOutcome::Unknown,
            Err(_) => StepOutcome::Failed,
        }
    }

    fn open_url(&mut self, url: &str) -> StepOutcome {
        match crate::app_launcher::open_web_url(url) {
            Ok(()) => StepOutcome::Done,
            Err(_error) => StepOutcome::Failed,
        }
    }

    fn run_script(
        &mut self,
        step: &MacroStep,
        timeout_ms: u64,
        cancel: &AtomicBool,
    ) -> ScriptOutcome {
        match crate::script_runner::run_script(step, &self.script_authorization, timeout_ms, cancel)
        {
            Ok(result) => ScriptOutcome::Completed {
                exit_code: result.exit_code,
                output: result.output,
                output_truncated: result.output_truncated,
            },
            Err(crate::script_runner::ScriptRunError::Unauthorized) => ScriptOutcome::Unauthorized,
            Err(crate::script_runner::ScriptRunError::TimedOut) => ScriptOutcome::TimedOut,
            Err(crate::script_runner::ScriptRunError::Cancelled) => ScriptOutcome::Cancelled,
            Err(crate::script_runner::ScriptRunError::Invalid)
            | Err(crate::script_runner::ScriptRunError::LaunchFailed) => {
                ScriptOutcome::LaunchFailed
            }
        }
    }
}

/// 非 Windows / 仿真环境：不接触真实系统；步骤一律 `Unknown`
/// （请求"本应发生"但环境无法确认，不谎报完成）。
pub struct UnsupportedStepperSource;

impl MacroStepperSource for UnsupportedStepperSource {
    fn create(&self) -> Box<dyn MacroStepper> {
        Box::new(UnsupportedStepper)
    }
}

pub struct UnsupportedStepper;

impl MacroStepper for UnsupportedStepper {
    fn open_application(&mut self, _target: &str, _timeout_ms: u64) -> StepOutcome {
        StepOutcome::Unknown
    }
    fn wait_for_application(
        &mut self,
        _target: &str,
        _state: ApplicationWaitState,
        _timeout_ms: u64,
    ) -> StepOutcome {
        StepOutcome::Unknown
    }
    fn send_shortcut(&mut self, _chord: &MacroChord) -> StepOutcome {
        StepOutcome::Unknown
    }
    fn focus_input(&mut self, _target: &str, _timeout_ms: u64) -> StepOutcome {
        StepOutcome::Unknown
    }
    fn focus_frontmost(&mut self, _timeout_ms: u64) -> StepOutcome {
        StepOutcome::Unknown
    }
    fn open_url(&mut self, _url: &str) -> StepOutcome {
        StepOutcome::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sayall_core::macros::{MacroParameters, MACRO_SCHEMA_VERSION};
    use std::sync::atomic::AtomicBool;
    use std::sync::Mutex as StdMutex;

    #[derive(Clone, Default)]
    struct RecordedCall {
        action: &'static str,
        arg: String,
        timeout_ms: u64,
    }

    struct FakeStepper {
        outcomes: Vec<StepOutcome>,
        calls: Arc<StdMutex<Vec<RecordedCall>>>,
    }

    impl MacroStepper for FakeStepper {
        fn open_application(&mut self, target: &str, timeout_ms: u64) -> StepOutcome {
            self.record("open_application", target, timeout_ms)
        }
        fn wait_for_application(
            &mut self,
            target: &str,
            _state: ApplicationWaitState,
            timeout_ms: u64,
        ) -> StepOutcome {
            self.record("wait_for_application", target, timeout_ms)
        }
        fn send_shortcut(&mut self, chord: &MacroChord) -> StepOutcome {
            self.record("send_shortcut", &chord.key, 0)
        }
        fn start_app_switcher(&mut self) -> StepOutcome {
            self.record("start_app_switcher", "", 0)
        }
        fn focus_input(&mut self, target: &str, timeout_ms: u64) -> StepOutcome {
            self.record("focus_input", target, timeout_ms)
        }
        fn focus_frontmost(&mut self, timeout_ms: u64) -> StepOutcome {
            self.record("focus_frontmost", "", timeout_ms)
        }
        fn open_url(&mut self, url: &str) -> StepOutcome {
            self.record("open_url", url, 0)
        }
    }

    impl FakeStepper {
        fn record(&mut self, action: &'static str, arg: &str, timeout_ms: u64) -> StepOutcome {
            self.calls.lock().unwrap().push(RecordedCall {
                action,
                arg: arg.to_owned(),
                timeout_ms,
            });
            if self.outcomes.is_empty() {
                StepOutcome::Done
            } else {
                self.outcomes.remove(0)
            }
        }
    }

    struct FakeClock {
        ms: StdMutex<u64>,
    }

    impl FakeClock {
        fn new() -> Self {
            Self {
                ms: StdMutex::new(0),
            }
        }
        fn advance(&self, delta: u64) {
            *self.ms.lock().unwrap() += delta;
        }
    }

    impl MacroClock for FakeClock {
        fn now_ms(&self) -> u64 {
            *self.ms.lock().unwrap()
        }
    }

    fn make_step(action: MacroAction, parameters: MacroParameters) -> MacroStep {
        MacroStep {
            step_id: "step.01".to_owned(),
            action,
            timeout_ms: None,
            parameters,
        }
    }

    fn make_definition(id: &str, steps: Vec<MacroStep>) -> MacroDefinition {
        MacroDefinition {
            schema_version: MACRO_SCHEMA_VERSION.to_owned(),
            macro_id: id.to_owned(),
            version: "1.0.0".to_owned(),
            name: "测试".to_owned(),
            summary: None,
            steps,
            repeat_count: 1,
        }
    }

    fn open_app_step() -> MacroStep {
        make_step(
            MacroAction::OpenApplication,
            MacroParameters {
                target: Some("notepad".to_owned()),
                ..MacroParameters::default()
            },
        )
    }

    fn run(
        definition: &MacroDefinition,
        library: &[MacroDefinition],
        outcomes: Vec<StepOutcome>,
        overall_timeout_ms: u64,
    ) -> (MacroRunReport, Vec<RecordedCall>) {
        let calls = Arc::new(StdMutex::new(Vec::new()));
        let mut stepper = FakeStepper {
            outcomes,
            calls: Arc::clone(&calls),
        };
        let clock = FakeClock::new();
        let cancel = AtomicBool::new(false);
        let mut ancestry = vec![definition.macro_id.clone()];
        let report = execute_macro(
            definition,
            library,
            &mut stepper,
            &clock,
            &cancel,
            overall_timeout_ms,
            0,
            &mut ancestry,
        );
        let calls = calls.lock().unwrap().clone();
        (report, calls)
    }

    #[test]
    fn sequential_steps_complete() {
        let definition = make_definition(
            "macro.aaaaaaa",
            vec![
                open_app_step(),
                make_step(
                    MacroAction::SendShortcut,
                    MacroParameters {
                        chord: Some(MacroChord {
                            modifiers: vec![MacroModifier::Control, MacroModifier::Alt],
                            key: "n".to_owned(),
                        }),
                        ..MacroParameters::default()
                    },
                ),
            ],
        );
        let (report, calls) = run(
            &definition,
            std::slice::from_ref(&definition),
            vec![],
            60_000,
        );
        assert_eq!(report.result, MacroTerminalResult::Completed);
        assert_eq!(report.steps.len(), 2);
        assert_eq!(calls[0].action, "open_application");
        assert_eq!(calls[1].action, "send_shortcut");
        assert_eq!(calls[1].arg, "n");
    }

    #[test]
    fn alt_tab_shortcut_starts_the_app_switcher_session() {
        let definition = make_definition(
            "macro.aaaaaaa",
            vec![make_step(
                MacroAction::SendShortcut,
                MacroParameters {
                    chord: Some(MacroChord {
                        modifiers: vec![MacroModifier::Alt],
                        key: "tab".to_owned(),
                    }),
                    ..MacroParameters::default()
                },
            )],
        );
        let (report, calls) = run(
            &definition,
            std::slice::from_ref(&definition),
            vec![],
            60_000,
        );
        assert_eq!(report.result, MacroTerminalResult::Completed);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].action, "start_app_switcher");
    }

    #[test]
    fn only_alt_tab_uses_the_app_switcher_session() {
        assert!(is_app_switcher_chord(&MacroChord {
            modifiers: vec![MacroModifier::Alt],
            key: "tab".to_owned(),
        }));
        assert!(!is_app_switcher_chord(&MacroChord {
            modifiers: vec![MacroModifier::Control, MacroModifier::Alt],
            key: "tab".to_owned(),
        }));
        assert!(!is_app_switcher_chord(&MacroChord {
            modifiers: vec![MacroModifier::Alt],
            key: "escape".to_owned(),
        }));
        assert!(!is_app_switcher_chord(&MacroChord {
            modifiers: vec![],
            key: "tab".to_owned(),
        }));
    }

    #[test]
    fn focus_frontmost_and_system_action_dispatch() {
        let definition = make_definition(
            "macro.aaaaaaa",
            vec![
                make_step(MacroAction::FocusFrontmost, MacroParameters::default()),
                make_step(
                    MacroAction::SystemAction,
                    MacroParameters {
                        chord: Some(MacroChord {
                            modifiers: vec![MacroModifier::Control],
                            key: "c".to_owned(),
                        }),
                        ..MacroParameters::default()
                    },
                ),
            ],
        );
        let (report, calls) = run(
            &definition,
            std::slice::from_ref(&definition),
            vec![],
            60_000,
        );
        assert_eq!(report.result, MacroTerminalResult::Completed);
        assert_eq!(calls[0].action, "focus_frontmost");
        assert_eq!(
            calls[0].timeout_ms, 10_000,
            "聚焦当前前台默认超时应覆盖聚焦服务重试预算"
        );
        assert_eq!(calls[1].action, "send_shortcut");
        assert_eq!(calls[1].arg, "c");
    }

    #[test]
    fn first_failure_stops_remaining_steps() {
        let definition = make_definition(
            "macro.aaaaaaa",
            vec![open_app_step(), open_app_step(), open_app_step()],
        );
        let (report, calls) = run(
            &definition,
            std::slice::from_ref(&definition),
            vec![StepOutcome::Failed],
            60_000,
        );
        assert_eq!(report.result, MacroTerminalResult::StepFailed);
        assert_eq!(report.steps.len(), 1);
        assert_eq!(calls.len(), 1); // 首个失败即停：后面的步骤不执行
        assert_eq!(report.steps[0].outcome, StepOutcome::Failed);
    }

    #[test]
    fn unknown_degrades_terminal_without_stopping() {
        let definition = make_definition("macro.aaaaaaa", vec![open_app_step(), open_app_step()]);
        let (report, _) = run(
            &definition,
            std::slice::from_ref(&definition),
            vec![StepOutcome::Unknown],
            60_000,
        );
        assert_eq!(
            report.result,
            MacroTerminalResult::CompletedWithUnknownResult
        );
        assert_eq!(report.steps.len(), 2);
    }

    #[test]
    fn missing_dependency_and_permission_denied_are_distinct_terminals() {
        let definition = make_definition("macro.aaaaaaa", vec![open_app_step()]);
        let (report, _) = run(
            &definition,
            std::slice::from_ref(&definition),
            vec![StepOutcome::MissingDependency],
            60_000,
        );
        assert_eq!(report.result, MacroTerminalResult::MissingDependency);
        let (report, _) = run(
            &definition,
            std::slice::from_ref(&definition),
            vec![StepOutcome::PermissionDenied],
            60_000,
        );
        assert_eq!(report.result, MacroTerminalResult::PermissionDenied);
    }

    #[test]
    fn cancel_before_first_step_returns_cancelled() {
        let definition = make_definition("macro.aaaaaaa", vec![open_app_step()]);
        let calls = Arc::new(StdMutex::new(Vec::new()));
        let mut stepper = FakeStepper {
            outcomes: vec![],
            calls: Arc::clone(&calls),
        };
        let clock = FakeClock::new();
        let cancel = AtomicBool::new(true);
        let mut ancestry = vec![definition.macro_id.clone()];
        let report = execute_macro(
            &definition,
            std::slice::from_ref(&definition),
            &mut stepper,
            &clock,
            &cancel,
            60_000,
            0,
            &mut ancestry,
        );
        assert_eq!(report.result, MacroTerminalResult::Cancelled);
        assert!(calls.lock().unwrap().is_empty());
    }

    #[test]
    fn overall_timeout_before_step_returns_timed_out() {
        let definition = make_definition("macro.aaaaaaa", vec![open_app_step()]);
        let mut stepper = FakeStepper {
            outcomes: vec![],
            calls: Arc::new(StdMutex::new(Vec::new())),
        };
        let clock = FakeClock::new();
        clock.advance(60_001);
        let cancel = AtomicBool::new(false);
        let mut ancestry = vec![definition.macro_id.clone()];
        let report = execute_macro(
            &definition,
            std::slice::from_ref(&definition),
            &mut stepper,
            &clock,
            &cancel,
            60_000,
            0,
            &mut ancestry,
        );
        assert_eq!(report.result, MacroTerminalResult::TimedOut);
    }

    #[test]
    fn effective_step_timeout_is_min_of_step_and_remaining() {
        let definition = make_definition(
            "macro.aaaaaaa",
            vec![MacroStep {
                timeout_ms: Some(8_000),
                ..open_app_step()
            }],
        );
        let calls = Arc::new(StdMutex::new(Vec::new()));
        let mut stepper = FakeStepper {
            outcomes: vec![],
            calls: Arc::clone(&calls),
        };
        let clock = FakeClock::new();
        let cancel = AtomicBool::new(false);
        let mut ancestry = vec![definition.macro_id.clone()];
        let _ = execute_macro(
            &definition,
            std::slice::from_ref(&definition),
            &mut stepper,
            &clock,
            &cancel,
            3_000,
            0,
            &mut ancestry,
        );
        let calls = calls.lock().unwrap().clone();
        assert_eq!(calls[0].timeout_ms, 3_000);
    }

    fn nested_definition(nested_id: &str) -> MacroDefinition {
        make_definition(
            "macro.parent1",
            vec![make_step(
                MacroAction::RunMacro,
                MacroParameters {
                    nested_macro_id: Some(nested_id.to_owned()),
                    nested_macro_name: Some("被引用".to_owned()),
                    ..MacroParameters::default()
                },
            )],
        )
    }

    #[test]
    fn nested_cycle_detected() {
        let parent = nested_definition("macro.parent1");
        let library = vec![parent.clone()];
        // ancestry 已包含自身 → 直接命中循环，不进入 stepper。
        let calls = Arc::new(StdMutex::new(Vec::new()));
        let mut stepper = FakeStepper {
            outcomes: vec![],
            calls: Arc::clone(&calls),
        };
        let clock = FakeClock::new();
        let cancel = AtomicBool::new(false);
        let mut ancestry = vec![parent.macro_id.clone()];
        let report = execute_macro(
            &parent,
            &library,
            &mut stepper,
            &clock,
            &cancel,
            60_000,
            0,
            &mut ancestry,
        );
        assert_eq!(report.result, MacroTerminalResult::CycleDetected);
        assert!(calls.lock().unwrap().is_empty());
    }

    #[test]
    fn nested_depth_limit_enforced() {
        let parent = nested_definition("macro.child01");
        let child = make_definition("macro.child01", vec![open_app_step()]);
        let library = vec![parent.clone(), child];
        let mut stepper = FakeStepper {
            outcomes: vec![],
            calls: Arc::new(StdMutex::new(Vec::new())),
        };
        let clock = FakeClock::new();
        let cancel = AtomicBool::new(false);
        // 人为把 ancestry 填到上限（模拟深链）。
        let mut ancestry: Vec<String> = (0..MAX_NESTED_DEPTH)
            .map(|index| format!("macro.depth{index:02}"))
            .collect();
        let report = execute_macro(
            &parent,
            &library,
            &mut stepper,
            &clock,
            &cancel,
            60_000,
            0,
            &mut ancestry,
        );
        assert_eq!(report.result, MacroTerminalResult::NestedTooDeep);
    }

    #[test]
    fn nested_missing_definition_is_missing_dependency() {
        let parent = nested_definition("macro.missing");
        let library = vec![parent.clone()];
        let (report, _) = run(&parent, &library, vec![], 60_000);
        assert_eq!(report.result, MacroTerminalResult::MissingDependency);
    }

    #[test]
    fn nested_missing_dependency_does_not_skip_later_nested_steps() {
        // 2026-10-19 现场：父动作里两个「执行已有组合动作」，第一个子动作的
        // focus_input 没有学习档案 ⇒ 父动作停在第一步。现在缺依赖只记在该步，
        // 后续步骤继续执行；终态仍如实报 missing_dependency。
        let parent = make_definition(
            "macro.parent1",
            vec![
                make_step(
                    MacroAction::RunMacro,
                    MacroParameters {
                        nested_macro_id: Some("macro.missing".to_owned()),
                        nested_macro_name: Some("缺失的子动作".to_owned()),
                        ..MacroParameters::default()
                    },
                ),
                make_step(
                    MacroAction::RunMacro,
                    MacroParameters {
                        nested_macro_id: Some("macro.child01".to_owned()),
                        nested_macro_name: Some("存在的子动作".to_owned()),
                        ..MacroParameters::default()
                    },
                ),
            ],
        );
        let child = make_definition("macro.child01", vec![open_app_step()]);
        let library = vec![parent.clone(), child];

        let (report, calls) = run(&parent, &library, vec![], 60_000);
        assert_eq!(report.result, MacroTerminalResult::MissingDependency);
        assert_eq!(report.steps.len(), 2, "两个嵌套步骤都必须出现在报告里");
        assert_eq!(report.steps[0].outcome, StepOutcome::MissingDependency);
        assert_eq!(report.steps[1].outcome, StepOutcome::Done);
        assert_eq!(calls.len(), 1, "第二个子动作必须真的执行");
        assert_eq!(calls[0].action, "open_application");
    }

    #[test]
    fn nested_execution_uses_launch_snapshot() {
        // 子动作在库里；执行父动作时用到的必须是**启动时快照**里的版本。
        let parent = nested_definition("macro.child01");
        let child = make_definition("macro.child01", vec![open_app_step()]);
        let library = vec![parent.clone(), child];
        let (report, calls) = run(&parent, &library, vec![], 60_000);
        assert_eq!(report.result, MacroTerminalResult::Completed);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].action, "open_application");
    }

    #[test]
    fn nested_unknown_propagates_as_unknown() {
        let parent = nested_definition("macro.child01");
        let child = make_definition("macro.child01", vec![open_app_step()]);
        let library = vec![parent.clone(), child];
        let (report, _) = run(&parent, &library, vec![StepOutcome::Unknown], 60_000);
        assert_eq!(
            report.result,
            MacroTerminalResult::CompletedWithUnknownResult
        );
    }

    #[test]
    fn nested_terminal_propagates_without_wrapping_as_step_failed() {
        let parent = nested_definition("macro.child01");
        let child = make_definition("macro.child01", vec![open_app_step()]);
        let library = vec![parent.clone(), child];
        let (report, _) = run(
            &parent,
            &library,
            vec![StepOutcome::PermissionDenied],
            60_000,
        );
        assert_eq!(report.result, MacroTerminalResult::PermissionDenied);
    }

    // ===== 循环执行（对齐 Mac PR #848）=====

    fn shortcut_step() -> MacroStep {
        make_step(
            MacroAction::SendShortcut,
            MacroParameters {
                chord: Some(MacroChord {
                    modifiers: Vec::new(),
                    key: "escape".to_owned(),
                }),
                ..MacroParameters::default()
            },
        )
    }

    #[test]
    fn repeat_count_runs_all_steps_in_order() {
        let mut definition =
            make_definition("macro.aaaaaaa", vec![open_app_step(), shortcut_step()]);
        definition.repeat_count = 3;
        let (report, calls) = run(
            &definition,
            std::slice::from_ref(&definition),
            vec![],
            180_000,
        );
        assert_eq!(report.result, MacroTerminalResult::Completed);
        let actions: Vec<&str> = calls.iter().map(|call| call.action).collect();
        assert_eq!(
            actions,
            vec![
                "open_application",
                "send_shortcut",
                "open_application",
                "send_shortcut",
                "open_application",
                "send_shortcut",
            ]
        );
        let iterations: Vec<u32> = report.steps.iter().map(|step| step.iteration).collect();
        assert_eq!(iterations, vec![1, 1, 2, 2, 3, 3]);
    }

    #[test]
    fn later_iteration_failure_stops_remaining_steps() {
        let mut definition =
            make_definition("macro.aaaaaaa", vec![open_app_step(), shortcut_step()]);
        definition.repeat_count = 3;
        let (report, calls) = run(
            &definition,
            std::slice::from_ref(&definition),
            vec![
                StepOutcome::Done,
                StepOutcome::Done,
                StepOutcome::Done,
                StepOutcome::Failed,
            ],
            180_000,
        );
        assert_eq!(report.result, MacroTerminalResult::StepFailed);
        assert_eq!(calls.len(), 4);
        let iterations: Vec<u32> = report.steps.iter().map(|step| step.iteration).collect();
        assert_eq!(iterations, vec![1, 1, 2, 2]);
        assert_eq!(
            report.steps.last().map(|step| step.outcome),
            Some(StepOutcome::Failed)
        );
    }

    #[test]
    fn unknown_result_continues_across_iterations() {
        let mut definition =
            make_definition("macro.aaaaaaa", vec![open_app_step(), shortcut_step()]);
        definition.repeat_count = 3;
        let (report, calls) = run(
            &definition,
            std::slice::from_ref(&definition),
            vec![
                StepOutcome::Done,
                StepOutcome::Unknown,
                StepOutcome::Done,
                StepOutcome::Unknown,
                StepOutcome::Done,
                StepOutcome::Unknown,
            ],
            180_000,
        );
        assert_eq!(
            report.result,
            MacroTerminalResult::CompletedWithUnknownResult
        );
        assert_eq!(calls.len(), 6);
        let iterations: Vec<u32> = report.steps.iter().map(|step| step.iteration).collect();
        assert_eq!(iterations, vec![1, 1, 2, 2, 3, 3]);
        assert_eq!(
            report.steps.last().map(|step| step.outcome),
            Some(StepOutcome::Unknown)
        );
    }

    /// 步骤完成后取消（含循环跨遍）：立即停止后续步骤，终态 Cancelled。
    struct CancelOnShortcutStepper {
        cancel: Arc<AtomicBool>,
        calls: Arc<StdMutex<usize>>,
    }

    impl MacroStepper for CancelOnShortcutStepper {
        fn open_application(&mut self, _target: &str, _timeout_ms: u64) -> StepOutcome {
            *self.calls.lock().unwrap() += 1;
            StepOutcome::Done
        }
        fn wait_for_application(
            &mut self,
            _target: &str,
            _state: ApplicationWaitState,
            _timeout_ms: u64,
        ) -> StepOutcome {
            StepOutcome::Done
        }
        fn send_shortcut(&mut self, _chord: &MacroChord) -> StepOutcome {
            *self.calls.lock().unwrap() += 1;
            self.cancel.store(true, Ordering::Relaxed);
            StepOutcome::Done
        }
        fn focus_input(&mut self, _target: &str, _timeout_ms: u64) -> StepOutcome {
            StepOutcome::Done
        }
        fn focus_frontmost(&mut self, _timeout_ms: u64) -> StepOutcome {
            StepOutcome::Done
        }
        fn open_url(&mut self, _url: &str) -> StepOutcome {
            StepOutcome::Done
        }
    }

    #[test]
    fn cancellation_stops_remaining_iterations() {
        let mut definition =
            make_definition("macro.aaaaaaa", vec![open_app_step(), shortcut_step()]);
        definition.repeat_count = 99;
        let cancel = Arc::new(AtomicBool::new(false));
        let calls = Arc::new(StdMutex::new(0_usize));
        let mut stepper = CancelOnShortcutStepper {
            cancel: Arc::clone(&cancel),
            calls: Arc::clone(&calls),
        };
        let clock = FakeClock::new();
        let mut ancestry = vec![definition.macro_id.clone()];
        let report = execute_macro(
            &definition,
            std::slice::from_ref(&definition),
            &mut stepper,
            &clock,
            &cancel,
            300_000,
            0,
            &mut ancestry,
        );
        assert_eq!(report.result, MacroTerminalResult::Cancelled);
        assert_eq!(*calls.lock().unwrap(), 2);
        assert_eq!(report.steps.len(), 2);
        assert_eq!(report.steps.last().map(|step| step.iteration), Some(1));
    }

    /// 整组超时在循环中途到期：不再开始后续迭代（对齐 Mac：循环会尊重整宏超时）。
    struct AdvancingStepper {
        clock: Arc<FakeClock>,
        step_cost_ms: u64,
        calls: Arc<StdMutex<usize>>,
    }

    impl MacroStepper for AdvancingStepper {
        fn open_application(&mut self, _target: &str, _timeout_ms: u64) -> StepOutcome {
            *self.calls.lock().unwrap() += 1;
            self.clock.advance(self.step_cost_ms);
            StepOutcome::Done
        }
        fn wait_for_application(
            &mut self,
            _target: &str,
            _state: ApplicationWaitState,
            _timeout_ms: u64,
        ) -> StepOutcome {
            StepOutcome::Done
        }
        fn send_shortcut(&mut self, _chord: &MacroChord) -> StepOutcome {
            StepOutcome::Done
        }
        fn focus_input(&mut self, _target: &str, _timeout_ms: u64) -> StepOutcome {
            StepOutcome::Done
        }
        fn focus_frontmost(&mut self, _timeout_ms: u64) -> StepOutcome {
            StepOutcome::Done
        }
        fn open_url(&mut self, _url: &str) -> StepOutcome {
            StepOutcome::Done
        }
    }

    #[test]
    fn overall_timeout_stops_remaining_iterations() {
        let mut definition = make_definition("macro.aaaaaaa", vec![open_app_step()]);
        definition.repeat_count = 99;
        let clock = Arc::new(FakeClock::new());
        let calls = Arc::new(StdMutex::new(0_usize));
        let mut stepper = AdvancingStepper {
            clock: Arc::clone(&clock),
            step_cost_ms: 30,
            calls: Arc::clone(&calls),
        };
        let cancel = AtomicBool::new(false);
        let mut ancestry = vec![definition.macro_id.clone()];
        let report = execute_macro(
            &definition,
            std::slice::from_ref(&definition),
            &mut stepper,
            clock.as_ref(),
            &cancel,
            100,
            0,
            &mut ancestry,
        );
        assert_eq!(report.result, MacroTerminalResult::TimedOut);
        let count = *calls.lock().unwrap();
        assert!(count > 0);
        assert!(count < 12, "超时后不应跑完 99 遍：{count}");
    }

    #[test]
    fn repeat_count_clamps_after_validation_for_runtime() {
        // 校验层已拒绝 0 / 100；运行器直接执行时按 1–99 收敛，不 panic 不空跑。
        assert_eq!(effective_repeat_count(0), 1);
        assert_eq!(effective_repeat_count(100), 99);
        assert_eq!(default_overall_timeout_ms(1), 60_000);
        assert_eq!(default_overall_timeout_ms(3), 180_000);
        assert_eq!(default_overall_timeout_ms(99), 300_000);
    }

    // ===== 本机脚本步骤（对齐 Mac #852 的输出保留与终态映射）=====

    struct ScriptFakeStepper {
        outcomes: Vec<ScriptOutcome>,
        calls: Arc<StdMutex<Vec<String>>>,
    }

    impl MacroStepper for ScriptFakeStepper {
        fn open_application(&mut self, _target: &str, _timeout_ms: u64) -> StepOutcome {
            StepOutcome::Done
        }
        fn wait_for_application(
            &mut self,
            _target: &str,
            _state: ApplicationWaitState,
            _timeout_ms: u64,
        ) -> StepOutcome {
            StepOutcome::Done
        }
        fn send_shortcut(&mut self, _chord: &MacroChord) -> StepOutcome {
            StepOutcome::Done
        }
        fn focus_input(&mut self, _target: &str, _timeout_ms: u64) -> StepOutcome {
            StepOutcome::Done
        }
        fn focus_frontmost(&mut self, _timeout_ms: u64) -> StepOutcome {
            StepOutcome::Done
        }
        fn open_url(&mut self, _url: &str) -> StepOutcome {
            StepOutcome::Done
        }
        fn run_script(
            &mut self,
            step: &MacroStep,
            _timeout_ms: u64,
            _cancel: &AtomicBool,
        ) -> ScriptOutcome {
            self.calls.lock().unwrap().push(step.step_id.clone());
            if self.outcomes.is_empty() {
                ScriptOutcome::Completed {
                    exit_code: 0,
                    output: String::new(),
                    output_truncated: false,
                }
            } else {
                self.outcomes.remove(0)
            }
        }
    }

    fn script_step(action: MacroAction, interpreter: &str, source: &str) -> MacroStep {
        MacroStep {
            step_id: "step.01".to_owned(),
            action,
            timeout_ms: None,
            parameters: MacroParameters {
                script_source: Some(source.to_owned()),
                script_interpreter: Some(interpreter.to_owned()),
                ..MacroParameters::default()
            },
        }
    }

    fn run_with_script_stepper(
        definition: &MacroDefinition,
        outcomes: Vec<ScriptOutcome>,
        overall_timeout_ms: u64,
    ) -> (MacroRunReport, usize) {
        let calls = Arc::new(StdMutex::new(Vec::new()));
        let mut stepper = ScriptFakeStepper {
            outcomes,
            calls: Arc::clone(&calls),
        };
        let clock = FakeClock::new();
        let cancel = AtomicBool::new(false);
        let mut ancestry = vec![definition.macro_id.clone()];
        let report = execute_macro(
            definition,
            std::slice::from_ref(definition),
            &mut stepper,
            &clock,
            &cancel,
            overall_timeout_ms,
            0,
            &mut ancestry,
        );
        let count = calls.lock().unwrap().len();
        (report, count)
    }

    #[test]
    fn script_output_persists_across_iterations() {
        let mut definition = make_definition(
            "macro.aaaaaaa",
            vec![script_step(
                MacroAction::RunPowerShellScript,
                "powershell",
                "Write-Output ok",
            )],
        );
        definition.repeat_count = 2;
        let (report, calls) = run_with_script_stepper(
            &definition,
            vec![
                ScriptOutcome::Completed {
                    exit_code: 0,
                    output: "first\n".to_owned(),
                    output_truncated: false,
                },
                ScriptOutcome::Completed {
                    exit_code: 0,
                    output: "second\n".to_owned(),
                    output_truncated: false,
                },
            ],
            120_000,
        );
        assert_eq!(report.result, MacroTerminalResult::Completed);
        assert_eq!(calls, 2);
        assert_eq!(report.steps.len(), 2);
        assert_eq!(report.steps[0].iteration, 1);
        assert_eq!(report.steps[1].iteration, 2);
        assert_eq!(
            report.steps[0]
                .script_result
                .as_ref()
                .map(|result| result.output.as_str()),
            Some("first\n")
        );
        assert_eq!(
            report.steps[1]
                .script_result
                .as_ref()
                .map(|result| result.output.as_str()),
            Some("second\n")
        );
        assert_eq!(report.detail, None);
    }

    #[test]
    fn nonzero_script_exit_stops_iterations_and_preserves_output() {
        let mut definition = make_definition(
            "macro.aaaaaaa",
            vec![script_step(MacroAction::RunBatchScript, "cmd", "exit /b 7")],
        );
        definition.repeat_count = 3;
        let (report, calls) = run_with_script_stepper(
            &definition,
            vec![
                ScriptOutcome::Completed {
                    exit_code: 0,
                    output: "ok\n".to_owned(),
                    output_truncated: false,
                },
                ScriptOutcome::Completed {
                    exit_code: 7,
                    output: "bad\n".to_owned(),
                    output_truncated: true,
                },
                ScriptOutcome::Completed {
                    exit_code: 0,
                    output: "unused\n".to_owned(),
                    output_truncated: false,
                },
            ],
            180_000,
        );
        assert_eq!(report.result, MacroTerminalResult::StepFailed);
        assert_eq!(report.detail.as_deref(), Some("script_exit_nonzero"));
        assert_eq!(calls, 2);
        assert_eq!(report.steps.len(), 2);
        let last = report.steps.last().unwrap();
        assert_eq!(last.outcome, StepOutcome::Failed);
        assert_eq!(last.iteration, 2);
        assert_eq!(
            last.script_result,
            Some(MacroScriptResult {
                exit_code: 7,
                output: "bad\n".to_owned(),
                output_truncated: true,
            })
        );
    }

    #[test]
    fn script_failure_outcomes_map_to_expected_terminals() {
        // 未授权：步骤记权限未授权，终态 PermissionDenied + 原因码。
        let definition = make_definition(
            "macro.aaaaaaa",
            vec![script_step(
                MacroAction::RunPowerShellScript,
                "powershell",
                "Write-Output ok",
            )],
        );
        let (report, _) =
            run_with_script_stepper(&definition, vec![ScriptOutcome::Unauthorized], 60_000);
        assert_eq!(report.result, MacroTerminalResult::PermissionDenied);
        assert_eq!(report.detail.as_deref(), Some("script_not_authorized"));
        assert_eq!(report.steps[0].outcome, StepOutcome::PermissionDenied);
        assert!(report.steps[0].script_result.is_none());

        // 超时 / 取消：整组同终态 + 原因码。
        let (report, _) =
            run_with_script_stepper(&definition, vec![ScriptOutcome::TimedOut], 60_000);
        assert_eq!(report.result, MacroTerminalResult::TimedOut);
        assert_eq!(report.detail.as_deref(), Some("script_timed_out"));
        assert_eq!(report.steps.len(), 1);
        assert_eq!(report.steps[0].outcome, StepOutcome::Failed);

        let (report, _) =
            run_with_script_stepper(&definition, vec![ScriptOutcome::Cancelled], 60_000);
        assert_eq!(report.result, MacroTerminalResult::Cancelled);
        assert_eq!(report.detail.as_deref(), Some("script_cancelled"));

        // 无法启动：步骤失败 + 原因码。
        let (report, _) =
            run_with_script_stepper(&definition, vec![ScriptOutcome::LaunchFailed], 60_000);
        assert_eq!(report.result, MacroTerminalResult::StepFailed);
        assert_eq!(report.detail.as_deref(), Some("script_launch_failed"));
        assert_eq!(report.steps[0].outcome, StepOutcome::Failed);
    }

    #[test]
    fn nested_script_detail_propagates_to_parent_report() {
        let parent = nested_definition("macro.child01");
        let child = make_definition(
            "macro.child01",
            vec![script_step(
                MacroAction::RunPowerShellScript,
                "powershell",
                "exit 1",
            )],
        );
        let library = vec![parent.clone(), child];
        let calls = Arc::new(StdMutex::new(Vec::new()));
        let mut stepper = ScriptFakeStepper {
            outcomes: vec![ScriptOutcome::Unauthorized],
            calls: Arc::clone(&calls),
        };
        let clock = FakeClock::new();
        let cancel = AtomicBool::new(false);
        let mut ancestry = vec![parent.macro_id.clone()];
        let report = execute_macro(
            &parent,
            &library,
            &mut stepper,
            &clock,
            &cancel,
            60_000,
            0,
            &mut ancestry,
        );
        assert_eq!(report.result, MacroTerminalResult::PermissionDenied);
        assert_eq!(report.detail.as_deref(), Some("script_not_authorized"));
        assert_eq!(report.steps.len(), 1);
        assert_eq!(report.steps[0].outcome, StepOutcome::PermissionDenied);
    }

    // ===== 绑定与转换 =====

    #[test]
    fn chord_conversion_roundtrip() {
        use crate::send_input::{KeyChord, KeyCode};
        let captured = KeyChord {
            keys: vec![KeyCode::LeftShift, KeyCode::LeftControl, KeyCode::N],
        };
        let macro_chord = key_chord_to_macro_chord(&captured).expect("合法录入组合");
        // 修饰键按固定显示顺序（Control → Alt → Shift → Win）。
        assert_eq!(
            macro_chord.modifiers,
            vec![MacroModifier::Control, MacroModifier::Shift]
        );
        assert_eq!(macro_chord.key, "n");
        let back = macro_chord_to_key_chord(&macro_chord).expect("可回落 KeyChord");
        assert_eq!(
            back.keys,
            vec![KeyCode::LeftControl, KeyCode::LeftShift, KeyCode::N]
        );
    }

    #[test]
    fn chord_conversion_rejects_modifier_only_and_multi_key() {
        use crate::send_input::{KeyChord, KeyCode};
        assert!(key_chord_to_macro_chord(&KeyChord {
            keys: vec![KeyCode::LeftControl]
        })
        .is_none());
        assert!(key_chord_to_macro_chord(&KeyChord {
            keys: vec![KeyCode::A, KeyCode::B]
        })
        .is_none());
    }

    /// 用户给出的常用快捷键清单（Codex/WorkBuddy 设置页）：每一条都必须能
    /// 从语义键名回落到可注入的 KeyChord。修饰键顺序不影响结果。
    #[test]
    fn common_shortcut_list_is_fully_representable() {
        let cases: &[(&[MacroModifier], &str)] = &[
            (&[MacroModifier::Control], "k"),
            (&[MacroModifier::Control], ","),
            (&[MacroModifier::Control], "f"),
            (&[], "return"),
            (&[MacroModifier::Shift], "return"),
            (&[MacroModifier::Control], "n"),
            (&[], "escape"),
            (&[MacroModifier::Control], "["),
            (&[MacroModifier::Control], "]"),
            (&[MacroModifier::Control, MacroModifier::Shift], "e"),
            (&[MacroModifier::Control], "b"),
            (&[MacroModifier::Control, MacroModifier::Shift], "b"),
            (&[], "f11"),
            (&[MacroModifier::Shift, MacroModifier::Alt], "w"),
            // Ctrl+"+":主键盘是 Ctrl+Shift+=，小键盘是 Ctrl+NumpadAdd。
            (&[MacroModifier::Control, MacroModifier::Shift], "="),
            (&[MacroModifier::Control], "numpad_add"),
            (&[MacroModifier::Control], "-"),
            (&[MacroModifier::Control], "0"),
            // "@" 在 Windows 上是 Shift+2。
            (&[MacroModifier::Shift], "2"),
            (&[], "/"),
            (&[MacroModifier::Control], "t"),
            (&[MacroModifier::Control], "w"),
            // 第二张图里的补充项。
            (&[MacroModifier::Control], "g"),
            (&[MacroModifier::Control], "l"),
            (&[MacroModifier::Control], "j"),
            (&[MacroModifier::Control, MacroModifier::Shift], "return"),
        ];

        for (modifiers, key) in cases {
            let chord = MacroChord {
                modifiers: modifiers.to_vec(),
                key: (*key).to_owned(),
            };
            assert!(
                macro_chord_to_key_chord(&chord).is_some(),
                "快捷键不可执行：{modifiers:?} + {key}"
            );
        }
    }

    #[test]
    fn macro_key_table_covers_named_and_letters() {
        use crate::send_input::KeyCode;
        assert_eq!(macro_key_to_key_code("return"), Some(KeyCode::Enter));
        assert_eq!(macro_key_to_key_code("escape"), Some(KeyCode::Escape));
        assert_eq!(macro_key_to_key_code("f12"), Some(KeyCode::F12));
        assert_eq!(macro_key_to_key_code("k"), Some(KeyCode::K));
        assert_eq!(macro_key_to_key_code("7"), Some(KeyCode::Digit7));
        for (name, key) in [
            (";", KeyCode::Oem1),
            ("=", KeyCode::OemPlus),
            (",", KeyCode::OemComma),
            ("-", KeyCode::OemMinus),
            (".", KeyCode::OemPeriod),
            ("/", KeyCode::Oem2),
            ("`", KeyCode::Oem3),
            ("[", KeyCode::Oem4),
            ("\\", KeyCode::Oem5),
            ("]", KeyCode::Oem6),
            ("'", KeyCode::Oem7),
        ] {
            assert_eq!(macro_key_to_key_code(name), Some(key), "{name}");
            assert_eq!(key_code_to_macro_key(&key), Some(name.to_owned()), "{name}");
        }
        // ISO 额外键 VK_OEM_102 与主 `\` 键字符相同，执行侧统一走 Oem5。
        assert_eq!(
            key_code_to_macro_key(&KeyCode::Oem102),
            Some("\\".to_owned())
        );
        for (name, key) in [
            ("numpad0", KeyCode::Numpad0),
            ("numpad1", KeyCode::Numpad1),
            ("numpad2", KeyCode::Numpad2),
            ("numpad3", KeyCode::Numpad3),
            ("numpad4", KeyCode::Numpad4),
            ("numpad5", KeyCode::Numpad5),
            ("numpad6", KeyCode::Numpad6),
            ("numpad7", KeyCode::Numpad7),
            ("numpad8", KeyCode::Numpad8),
            ("numpad9", KeyCode::Numpad9),
            ("numpad_multiply", KeyCode::NumpadMultiply),
            ("numpad_add", KeyCode::NumpadAdd),
            ("numpad_subtract", KeyCode::NumpadSubtract),
            ("numpad_decimal", KeyCode::NumpadDecimal),
            ("numpad_divide", KeyCode::NumpadDivide),
            ("numlock", KeyCode::NumLock),
        ] {
            assert_eq!(macro_key_to_key_code(name), Some(key), "{name}");
            assert_eq!(key_code_to_macro_key(&key), Some(name.to_owned()), "{name}");
        }
        assert_eq!(macro_key_to_key_code("unknown-key"), None);
    }

    // ===== MacroRuntime =====

    struct BlockingStepper {
        release: Arc<AtomicBool>,
    }

    impl MacroStepper for BlockingStepper {
        fn open_application(&mut self, _target: &str, _timeout_ms: u64) -> StepOutcome {
            while !self.release.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            StepOutcome::Done
        }
        fn wait_for_application(
            &mut self,
            _target: &str,
            _state: ApplicationWaitState,
            _timeout_ms: u64,
        ) -> StepOutcome {
            StepOutcome::Done
        }
        fn send_shortcut(&mut self, _chord: &MacroChord) -> StepOutcome {
            StepOutcome::Done
        }
        fn focus_input(&mut self, _target: &str, _timeout_ms: u64) -> StepOutcome {
            StepOutcome::Done
        }
        fn focus_frontmost(&mut self, _timeout_ms: u64) -> StepOutcome {
            StepOutcome::Done
        }
        fn open_url(&mut self, _url: &str) -> StepOutcome {
            StepOutcome::Done
        }
    }

    struct BlockingSource {
        release: Arc<AtomicBool>,
    }

    impl MacroStepperSource for BlockingSource {
        fn create(&self) -> Box<dyn MacroStepper> {
            Box::new(BlockingStepper {
                release: Arc::clone(&self.release),
            })
        }
    }

    struct InstantSource;

    impl MacroStepperSource for InstantSource {
        fn create(&self) -> Box<dyn MacroStepper> {
            Box::new(FakeStepper {
                outcomes: vec![],
                calls: Arc::new(StdMutex::new(Vec::new())),
            })
        }
    }

    fn runtime_with_library() -> MacroRuntime {
        let runtime = MacroRuntime::new(Arc::new(InstantSource));
        runtime.set_library(MacroLibraryDocument {
            format_version: sayall_core::MACRO_LIBRARY_FORMAT_VERSION,
            definitions: vec![make_definition("macro.aaaaaaa", vec![open_app_step()])],
        });
        runtime
    }

    #[test]
    fn runtime_rejects_unknown_macro_and_malformed_definition() {
        let runtime = runtime_with_library();
        assert_eq!(
            runtime.start("macro.missing").unwrap_err(),
            MacroStartError::NotFound
        );
        let mut broken = make_definition("macro.bbbbbbb", vec![open_app_step()]);
        broken.name = String::new();
        match runtime.start_definition(broken).unwrap_err() {
            MacroStartError::Invalid(codes) => assert!(codes.contains(&"name_empty".to_owned())),
            other => panic!("expected invalid, got {other:?}"),
        }
    }

    #[test]
    fn runtime_rejects_same_macro_reentry_and_reports_terminal() {
        let release = Arc::new(AtomicBool::new(false));
        let runtime = MacroRuntime::new(Arc::new(BlockingSource {
            release: Arc::clone(&release),
        }));
        runtime.set_library(MacroLibraryDocument {
            format_version: sayall_core::MACRO_LIBRARY_FORMAT_VERSION,
            definitions: vec![make_definition("macro.aaaaaaa", vec![open_app_step()])],
        });
        runtime.start("macro.aaaaaaa").expect("首次受理");
        // 阻塞型 stepper：第二路必须被拒（同宏重入）。
        assert_eq!(
            runtime.start("macro.aaaaaaa").unwrap_err(),
            MacroStartError::AlreadyRunning
        );
        // 取消后线程收尾，报告落盘。
        assert!(runtime.cancel("macro.aaaaaaa"));
        release.store(true, Ordering::Relaxed);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            if let Some(report) = runtime.last_report("macro.aaaaaaa") {
                assert_eq!(report.result, MacroTerminalResult::Cancelled);
                break;
            }
            assert!(std::time::Instant::now() < deadline, "执行线程未结束");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!runtime.is_running("macro.aaaaaaa"));
    }

    #[test]
    fn runtime_uses_launch_snapshot_for_nested_resolution() {
        // 启动后改写库（模拟运行中被保存）：本次执行仍用启动时快照。
        let release = Arc::new(AtomicBool::new(false));
        let runtime = MacroRuntime::new(Arc::new(BlockingSource {
            release: Arc::clone(&release),
        }));
        let parent = nested_definition("macro.child01");
        runtime.set_library(MacroLibraryDocument {
            format_version: sayall_core::MACRO_LIBRARY_FORMAT_VERSION,
            definitions: vec![
                parent,
                make_definition("macro.child01", vec![open_app_step()]),
            ],
        });
        runtime.start("macro.parent1").expect("受理");
        // 运行中把子动作删掉：不影响本次（快照里还在）。
        runtime.set_library(MacroLibraryDocument {
            format_version: sayall_core::MACRO_LIBRARY_FORMAT_VERSION,
            definitions: vec![],
        });
        release.store(true, Ordering::Relaxed);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            if let Some(report) = runtime.last_report("macro.parent1") {
                assert_eq!(report.result, MacroTerminalResult::Completed);
                break;
            }
            assert!(std::time::Instant::now() < deadline, "执行线程未结束");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// 2026-10-15 现场回归：UWP 应用（计算器）窗口归属于 ApplicationFrameHost，
    /// 按进程等窗口永远等不到；进程已在 ⇒ 必须报「结果不可确认」而不是失败，
    /// 后续步骤不能因此中止。
    #[cfg(windows)]
    #[test]
    fn open_application_timeout_reports_unknown_when_process_is_running() {
        assert_eq!(open_application_timeout_outcome(true), StepOutcome::Unknown);
        assert_eq!(open_application_timeout_outcome(false), StepOutcome::Failed);
    }

    #[cfg(windows)]
    #[test]
    fn await_target_foreground_activates_then_confirms() {
        let base = std::time::Instant::now();
        let elapsed = std::cell::Cell::new(0_u64);
        let checks = std::cell::Cell::new(0_u32);
        let activations = std::cell::Cell::new(0_u32);
        let sleeps = std::cell::Cell::new(0_u32);
        let confirmed = await_target_foreground(
            "app",
            base + std::time::Duration::from_millis(500),
            || base + std::time::Duration::from_millis(elapsed.get()),
            |_| {
                let count = checks.get() + 1;
                checks.set(count);
                count >= 3
            },
            |_| activations.set(activations.get() + 1),
            |duration| {
                sleeps.set(sleeps.get() + 1);
                elapsed.set(elapsed.get() + duration.as_millis() as u64);
            },
        );
        assert!(confirmed);
        assert_eq!(activations.get(), 1);
        assert_eq!(sleeps.get(), 1);
        assert_eq!(elapsed.get(), 80);
    }

    #[cfg(windows)]
    #[test]
    fn await_target_foreground_stops_at_deadline() {
        let base = std::time::Instant::now();
        let elapsed = std::cell::Cell::new(0_u64);
        let activations = std::cell::Cell::new(0_u32);
        let confirmed = await_target_foreground(
            "app",
            base + std::time::Duration::from_millis(160),
            || base + std::time::Duration::from_millis(elapsed.get()),
            |_| false,
            |_| activations.set(activations.get() + 1),
            |duration| elapsed.set(elapsed.get() + duration.as_millis() as u64),
        );
        assert!(!confirmed);
        assert_eq!(activations.get(), 2);
        assert_eq!(elapsed.get(), 160);
    }

    #[cfg(windows)]
    #[test]
    fn await_target_foreground_uses_one_attempt_when_budget_is_exhausted() {
        let base = std::time::Instant::now();
        let activations = std::cell::Cell::new(0_u32);
        let confirmed = await_target_foreground(
            "app",
            base,
            || base,
            |_| false,
            |_| activations.set(activations.get() + 1),
            |_| panic!("预算为 0 不得等待"),
        );
        assert!(!confirmed);
        assert_eq!(activations.get(), 1);
    }

    #[cfg(windows)]
    #[derive(Default)]
    struct FocusWaitRecorder {
        calls: StdMutex<Vec<(&'static str, String, u64)>>,
        fail_wait: AtomicBool,
    }

    #[cfg(windows)]
    impl crate::button_mapping::MappingInjector for FocusWaitRecorder {
        fn tap(&self, _chord: &crate::send_input::KeyChord) -> Result<(), String> {
            Err("unused".to_owned())
        }
        fn scroll(
            &self,
            _direction: crate::send_input::ScrollDirection,
            _steps: u16,
        ) -> Result<(), String> {
            Err("unused".to_owned())
        }
        fn mouse_click(&self, _kind: crate::send_input::MouseClickKind) -> Result<(), String> {
            Err("unused".to_owned())
        }
        fn mouse_move(
            &self,
            _direction: crate::send_input::MoveDirection,
            _distance: u16,
        ) -> Result<(), String> {
            Err("unused".to_owned())
        }
        fn launch_app(&self, _target: &str) -> Result<(), String> {
            Err("unused async path".to_owned())
        }
        fn focus_frontmost(&self) -> Result<(), String> {
            Err("unused async path".to_owned())
        }
        fn launch_app_and_focus(
            &self,
            _target: &str,
            _profile: Option<&crate::focus::AppFocusProfile>,
        ) -> Result<(), String> {
            Err("unused async path".to_owned())
        }
        fn launch_app_and_focus_waiting(
            &self,
            target: &str,
            _profile: Option<&crate::focus::AppFocusProfile>,
            timeout_ms: u64,
        ) -> Result<(), String> {
            self.calls
                .lock()
                .unwrap()
                .push(("focus_input", target.to_owned(), timeout_ms));
            if self.fail_wait.load(Ordering::Relaxed) {
                Err("focus_wait_timeout".to_owned())
            } else {
                Ok(())
            }
        }
        fn focus_frontmost_waiting(&self, timeout_ms: u64) -> Result<(), String> {
            self.calls
                .lock()
                .unwrap()
                .push(("focus_frontmost", String::new(), timeout_ms));
            if self.fail_wait.load(Ordering::Relaxed) {
                Err("focus_wait_timeout".to_owned())
            } else {
                Ok(())
            }
        }
        fn learn_focus_target(&self) -> Result<crate::focus::RecordedFocusTarget, String> {
            Err("unused".to_owned())
        }
    }

    #[cfg(windows)]
    #[test]
    fn focus_steps_use_waiting_injector_with_effective_timeout() {
        let recorder = Arc::new(FocusWaitRecorder::default());
        let mut stepper = WindowsMacroStepper {
            injector: Arc::clone(&recorder) as Arc<dyn crate::button_mapping::MappingInjector>,
            focus_profiles: Arc::new(|_target: &str| None::<crate::focus::AppFocusProfile>),
            script_authorization: Arc::new(ScriptAuthorization::in_memory()),
        };
        assert_eq!(stepper.focus_input("chrome", 7_000), StepOutcome::Unknown);
        assert_eq!(stepper.focus_frontmost(9_000), StepOutcome::Done);
        {
            let calls = recorder.calls.lock().unwrap();
            assert_eq!(calls.len(), 2);
            assert_eq!(calls[0].0, "focus_input");
            assert_eq!(calls[0].1, "chrome");
            assert_eq!(calls[0].2, 7_000);
            assert_eq!(calls[1].0, "focus_frontmost");
            assert_eq!(calls[1].2, 9_000);
        }
        recorder.fail_wait.store(true, Ordering::Relaxed);
        assert_eq!(stepper.focus_input("chrome", 7_000), StepOutcome::Failed);
        assert_eq!(stepper.focus_frontmost(9_000), StepOutcome::Failed);
    }
}
