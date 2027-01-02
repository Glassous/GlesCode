use std::time::{Duration, Instant};

/// 按钮与列表项底色悬停过渡时长（毫秒）。
pub const HOVER_MS: u32 = 120;
/// 菜单、命令面板、确认框淡入与 4px 轻位移时长（毫秒）。
pub const POPOVER_MS: u32 = 200;
/// 菜单与浮层淡入时的垂直位移量（像素）。
pub const POPOVER_OFFSET_PX: f32 = 4.0;
/// 文件树、侧边栏与底部面板展开/收起时长（毫秒）。
pub const PANEL_MS: u32 = 280;
/// 标签活动指示条滑动时长（毫秒）。
pub const TAB_INDICATOR_MS: u32 = 200;
/// 通知淡入淡出时长与普通通知停留时长（毫秒）。
pub const TOAST_FADE_MS: u32 = 200;
pub const TOAST_HOLD_MS: u32 = 3400;

/// 快速起步、接近终点柔和减速的缓动曲线（匹配 cubic-bezier(0.16, 1.0, 0.3, 1.0)）。
pub fn ease_out_gentle(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    // 精确求值 cubic-bezier(0.16, 1.0, 0.3, 1.0)
    cubic_bezier_y(t, 0.16, 1.0, 0.3, 1.0)
}

/// 标准舒缓减速曲线（ease-out-cubic）。
pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

fn cubic_bezier_sample(u: f32, p1: f32, p2: f32) -> f32 {
    let inv = 1.0 - u;
    3.0 * inv * inv * u * p1 + 3.0 * inv * u * u * p2 + u * u * u
}

fn cubic_bezier_slope(u: f32, p1: f32, p2: f32) -> f32 {
    let inv = 1.0 - u;
    3.0 * inv * inv * p1 + 6.0 * inv * u * (p2 - p1) + 3.0 * u * u * (1.0 - p2)
}

fn cubic_bezier_y(x: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let mut u = x;
    for _ in 0..6 {
        let err = cubic_bezier_sample(u, x1, x2) - x;
        if err.abs() < 1e-5 {
            break;
        }
        let d = cubic_bezier_slope(u, x1, x2);
        if d.abs() < 1e-6 {
            break;
        }
        u = (u - err / d).clamp(0.0, 1.0);
    }
    cubic_bezier_sample(u, y1, y2)
}

/// 可中途反向、动画完成后自动停止请求帧的标量过渡轨道。
#[derive(Debug, Clone)]
pub struct AnimatedScalar {
    from: f32,
    to: f32,
    started_at: Instant,
    duration: Duration,
    active: bool,
}

impl AnimatedScalar {
    pub fn settled(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            started_at: Instant::now(),
            duration: Duration::ZERO,
            active: false,
        }
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    /// 将目标设为 `target`；若处于过渡中途则从当前采样值无缝反向，绝不跳变。
    pub fn set_target_at(
        &mut self,
        target: f32,
        duration_ms: u32,
        reduced_motion: bool,
        now: Instant,
    ) {
        if (self.to - target).abs() < 1e-4 && !self.active {
            return;
        }
        let current = self.sample_at(now);
        if reduced_motion || duration_ms == 0 || (current - target).abs() < 1e-4 {
            self.from = target;
            self.to = target;
            self.started_at = now;
            self.duration = Duration::ZERO;
            self.active = false;
            return;
        }
        self.from = current;
        self.to = target;
        self.started_at = now;
        self.duration = Duration::from_millis(duration_ms as u64);
        self.active = true;
    }

    pub fn set_target(&mut self, target: f32, duration_ms: u32, reduced_motion: bool) {
        self.set_target_at(target, duration_ms, reduced_motion, Instant::now());
    }

    pub fn snap(&mut self, value: f32) {
        self.from = value;
        self.to = value;
        self.duration = Duration::ZERO;
        self.active = false;
    }

    pub fn sample_at(&self, now: Instant) -> f32 {
        if !self.active || self.duration.is_zero() {
            return self.to;
        }
        let elapsed = now.saturating_duration_since(self.started_at);
        let raw = (elapsed.as_secs_f32() / self.duration.as_secs_f32()).clamp(0.0, 1.0);
        if raw >= 1.0 {
            return self.to;
        }
        let eased = ease_out_gentle(raw);
        self.from + (self.to - self.from) * eased
    }

    pub fn sample(&self) -> f32 {
        self.sample_at(Instant::now())
    }

    /// 推进一帧；返回 `true` 表示仍在动画中（需要继续请求下一帧），
    /// 返回 `false` 表示已到达终点并彻底停止请求帧。
    pub fn tick_at(&mut self, now: Instant) -> bool {
        if !self.active {
            return false;
        }
        if now.saturating_duration_since(self.started_at) >= self.duration {
            self.from = self.to;
            self.active = false;
            return false;
        }
        true
    }

    pub fn tick(&mut self) -> bool {
        self.tick_at(Instant::now())
    }

    pub fn is_animating(&self) -> bool {
        self.active
    }
}

/// 浮层（命令面板、工作区菜单、确认框）的淡入/关闭状态。
/// 关闭中的浮层立刻停止拦截鼠标事件（`is_interactive() == false`），保障输入优先。
#[derive(Debug, Clone)]
pub struct OverlayMotion {
    progress: AnimatedScalar,
    open: bool,
}

impl Default for OverlayMotion {
    fn default() -> Self {
        Self {
            progress: AnimatedScalar::settled(0.0),
            open: false,
        }
    }
}

impl OverlayMotion {
    pub fn open(&mut self, reduced_motion: bool) {
        self.open = true;
        self.progress
            .set_target(1.0, POPOVER_MS, reduced_motion);
    }

    pub fn close(&mut self, reduced_motion: bool) {
        self.open = false;
        self.progress
            .set_target(0.0, POPOVER_MS, reduced_motion);
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// 仅在逻辑打开态才拦截点击与遮挡背景；进入关闭态立刻放行所有交互。
    pub fn is_interactive(&self) -> bool {
        self.open
    }

    pub fn is_visible(&self) -> bool {
        self.open || self.progress.sample() > 0.01
    }

    pub fn tick(&mut self) -> bool {
        self.progress.tick()
    }

    /// 返回 `(opacity, translate_y_px)`。减少动态效果时无位移（`offset = 0`）。
    pub fn sample(&self, reduced_motion: bool) -> (f32, f32) {
        let p = self.progress.sample().clamp(0.0, 1.0);
        let offset = if reduced_motion {
            0.0
        } else {
            (1.0 - p) * POPOVER_OFFSET_PX
        };
        (p, offset)
    }
}

/// 编辑器平滑滚轮阻尼控制器：减少动态效果时立即取消惯性。
#[derive(Debug, Clone, Default)]
pub struct SmoothScrollTrack {
    active: bool,
    target_y: f32,
    current_y: f32,
    last_tick: Option<Instant>,
}

impl SmoothScrollTrack {
    pub fn add_delta(
        &mut self,
        current_y: f32,
        delta_y: f32,
        min_y: f32,
        max_y: f32,
        enabled: bool,
        now: Instant,
    ) -> f32 {
        let base = if self.active && (self.current_y - current_y).abs() < 48.0 {
            self.target_y
        } else {
            current_y
        };
        let next_target = (base + delta_y).clamp(min_y, max_y);
        if !enabled {
            self.active = false;
            self.target_y = next_target;
            self.current_y = next_target;
            self.last_tick = None;
            return next_target;
        }
        self.current_y = current_y;
        self.target_y = next_target;
        self.active = (self.target_y - self.current_y).abs() >= 0.5;
        self.last_tick = Some(now);
        // 首帧即推进一小步保证按键/滚轮零滞后感
        self.step(now + Duration::from_millis(16)).unwrap_or(next_target)
    }

    pub fn step(&mut self, now: Instant) -> Option<f32> {
        if !self.active {
            return None;
        }
        let dt = self
            .last_tick
            .map(|prev| now.saturating_duration_since(prev).as_secs_f32())
            .unwrap_or(0.016)
            .clamp(0.004, 0.05);
        self.last_tick = Some(now);
        // 指数衰减逼近（约 65ms 时间常数，顺滑且不拖泥带水）
        let alpha = 1.0 - (-dt / 0.065).exp();
        self.current_y += (self.target_y - self.current_y) * alpha;
        if (self.target_y - self.current_y).abs() < 0.5 {
            self.current_y = self.target_y;
            self.active = false;
            self.last_tick = None;
        }
        Some(self.current_y)
    }

    pub fn cancel(&mut self) {
        self.active = false;
        self.last_tick = None;
    }

    pub fn is_active(&self) -> bool {
        self.active
    }
}

/// 根据全局 `Theme` 同步 `gpui-component` 动效时长与 `App::set_reduce_motion`。
pub fn apply_motion_policy(reduced_motion: bool, cx: &mut gpui::App) {
    cx.set_reduce_motion(reduced_motion);
    gpui_component::Theme::update(cx, |theme| {
        if reduced_motion {
            theme.motion.duration_fast = Duration::ZERO;
            theme.motion.duration_normal = Duration::ZERO;
            theme.motion.duration_slow = Duration::ZERO;
        } else {
            theme.motion.duration_fast = Duration::from_millis(HOVER_MS as u64);
            theme.motion.duration_normal = Duration::from_millis(POPOVER_MS as u64);
            theme.motion.duration_slow = Duration::from_millis(PANEL_MS as u64);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverse_mid_animation_starts_from_current_value_and_stops_at_end() {
        let t0 = Instant::now();
        let mut scalar = AnimatedScalar::settled(0.0);
        scalar.set_target_at(1.0, PANEL_MS, false, t0);
        assert!(scalar.is_animating());

        let t_mid = t0 + Duration::from_millis(100);
        let mid_val = scalar.sample_at(t_mid);
        assert!(mid_val > 0.3 && mid_val < 0.99, "mid_val={mid_val}");

        // 在展开中途反向关闭，起点应为当前值而非 1.0
        scalar.set_target_at(0.0, PANEL_MS, false, t_mid);
        assert!((scalar.sample_at(t_mid) - mid_val).abs() < 1e-4);

        let t_done = t_mid + Duration::from_millis(PANEL_MS as u64 + 5);
        assert!(!scalar.tick_at(t_done));
        assert!(!scalar.is_animating());
        assert_eq!(scalar.sample_at(t_done), 0.0);
    }

    #[test]
    fn reduced_motion_snaps_immediately_without_offset_or_inertia() {
        let t0 = Instant::now();
        let mut scalar = AnimatedScalar::settled(0.0);
        scalar.set_target_at(1.0, PANEL_MS, true, t0);
        assert!(!scalar.is_animating());
        assert_eq!(scalar.sample_at(t0), 1.0);

        let mut overlay = OverlayMotion::default();
        overlay.open(true);
        assert!(overlay.is_interactive());
        assert_eq!(overlay.sample(true), (1.0, 0.0));
        overlay.close(true);
        assert!(!overlay.is_interactive());
        assert!(!overlay.is_visible());

        let mut scroll = SmoothScrollTrack::default();
        let y = scroll.add_delta(0.0, -120.0, -1000.0, 0.0, false, t0);
        assert_eq!(y, -120.0);
        assert!(!scroll.is_active());
    }

    #[test]
    fn closing_overlay_stops_blocking_input_immediately() {
        let mut overlay = OverlayMotion::default();
        overlay.open(false);
        assert!(overlay.is_interactive());
        overlay.close(false);
        // 即使仍在 200ms 淡出过程中，也不再拦截点击
        assert!(!overlay.is_interactive());
    }

    #[test]
    fn smooth_scroll_converges_and_deactivates() {
        let mut t = Instant::now();
        let mut scroll = SmoothScrollTrack::default();
        let _ = scroll.add_delta(0.0, -180.0, -2000.0, 0.0, true, t);
        assert!(scroll.is_active());
        for _ in 0..80 {
            t += Duration::from_millis(16);
            if scroll.step(t).is_none() {
                break;
            }
        }
        assert!(!scroll.is_active());
    }
}
