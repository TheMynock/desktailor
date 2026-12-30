// Geometry and layout of the task buttons. Split out of tasks.rs to keep that
// file focused on window state and the bar module.

use super::*;

// ----------------------------------------------------------- geometry -------

/// What fits on the bar: button sizes, how many rows fit, and whether a
/// chevron is needed for the rest.
pub(super) struct RowLayout {
    pub(super) widths: Vec<f32>,
    pub(super) visible: usize,
    pub(super) more: bool,
}

/// What a button looks like on this bar: an icon-only button follows the icon
/// size, and a thin bar has no room for titles.
#[derive(Clone, Copy)]
pub(super) struct Metrics {
    pub(super) icon_w: f32,
    pub(super) titles: bool,
    /// Space between two buttons, logical pixels.
    pub(super) gap: f32,
    /// The Quick Launch divider, when both sections show.
    pub(super) split: Option<usize>,
}

/// The button metrics of one bar. The timer of a bar can run while another
/// bar is active, so a refresh passes its own bar's config here.
pub(super) fn metrics_in(cfg: &BarCfg, split: Option<usize>) -> Metrics {
    let thickness = cfg.panel.thickness as f32;
    let icon = cfg.tasks.icon_logical(cfg.panel.thickness);
    Metrics {
        icon_w: (icon + ICON_PAD).clamp(ICON_W_MIN, ICON_W_MAX),
        // Same rule as `icon_px` and as the module height in host.rs, and the
        // "icons only" option takes the titles away.
        titles: cfg.tasks.text == TasksText::Running && thickness - 8.0 >= TITLE_H,
        gap: cfg.tasks.spacing.clamp(0, 24) as f32,
        split,
    }
}

pub(super) fn metrics(split: Option<usize>) -> Metrics {
    metrics_in(&crate::current_bar(), split)
}

/// Quick Launch splits the rows into pins, then open windows, when both are
/// there. The answer is the index of the first window.
pub(super) fn split_of(quick: bool, rows: &[Row]) -> Option<usize> {
    if !quick {
        return None;
    }
    let pins = rows.iter().take_while(|r| r.pinned.is_some()).count();
    (pins > 0 && pins < rows.len()).then_some(pins)
}

/// Length the buttons need along the bar. With `titles` every open window has
/// room for its title; without it every button is icon sized.
pub(super) fn needed(
    rows: &[Row],
    titles: bool,
    icon_w: f32,
    gap: f32,
    split: Option<usize>,
) -> f32 {
    if rows.is_empty() {
        return 0.0;
    }
    let n = rows.len() as f32;
    let running = rows.iter().filter(|r| r.hwnd.is_some()).count() as f32;
    let mut width = if titles {
        MIN_W * running + icon_w * (n - running)
    } else {
        icon_w * n
    };
    width += gap * (n - 1.0);
    if has_divider(rows.len(), split) {
        width += SECTION_W;
    }
    width
}

/// True when the divider sits between two sections that both have a row.
pub(super) fn has_divider(rows: usize, split: Option<usize>) -> bool {
    split.is_some_and(|s| s > 0 && s < rows)
}

/// The length the buttons need in a dock, logical pixels. A vertical bar
/// stacks them, so their height is what counts there.
pub(super) fn dock_need(rows: &[Row], vertical: bool, m: Metrics) -> i32 {
    if rows.is_empty() {
        return 0;
    }
    let n = rows.len() as f32;
    let mut px = if vertical {
        VERTICAL_W * n + m.gap * (n - 1.0)
    } else {
        needed(rows, m.titles, m.icon_w, m.gap, m.split)
    };
    if vertical && has_divider(rows.len(), m.split) {
        px += SECTION_W;
    }
    (px + DOCK_SLACK).ceil() as i32
}

/// Button sizes along the main axis. Open windows share the free space (up to
/// a limit) when every one of them has room for its title. When the titles do
/// not fit, every button is icon sized: a button is never left half wide, so a
/// running app and a pinned app look alike. When even icon-only buttons do not
/// fit, the last rows move behind the chevron.
pub(super) fn row_layout(rows: &[Row], available: f32, vertical: bool, m: Metrics) -> RowLayout {
    if rows.is_empty() {
        return RowLayout {
            widths: Vec::new(),
            visible: 0,
            more: false,
        };
    }
    if vertical {
        let n = rows.len();
        let total = VERTICAL_W * n as f32
            + m.gap * (n - 1) as f32
            + if has_divider(n, m.split) {
                SECTION_W
            } else {
                0.0
            };
        if total <= available {
            return RowLayout {
                widths: rows.iter().map(|_| VERTICAL_W).collect(),
                visible: n,
                more: false,
            };
        }
        // A side bar has a chevron too, at its end, so the rest of the
        // buttons stay within reach.
        let mut fit = 0;
        for k in 1..=n {
            let extra = if m.split.is_some_and(|s| s < k) {
                SECTION_W
            } else {
                0.0
            };
            let used = VERTICAL_W * k as f32 + m.gap * k as f32 + MORE_W + extra;
            if used > available {
                break;
            }
            fit = k;
        }
        return RowLayout {
            widths: rows.iter().take(fit).map(|_| VERTICAL_W).collect(),
            visible: fit,
            more: true,
        };
    }

    let n = rows.len();
    let least = needed(rows, false, m.icon_w, m.gap, m.split);
    let titles = needed(rows, true, m.icon_w, m.gap, m.split);
    // A thin bar shows icons only, so it asks for no title room.
    if m.titles && available >= titles && titles > least {
        let running = rows.iter().filter(|r| r.hwnd.is_some()).count() as f32;
        let icons = n as f32 - running;
        let gaps = m.gap * (n - 1) as f32
            + if has_divider(n, m.split) {
                SECTION_W
            } else {
                0.0
            };
        let each = ((available - icons * m.icon_w - gaps) / running).clamp(MIN_W, MAX_W);
        return RowLayout {
            widths: rows
                .iter()
                .map(|r| if r.hwnd.is_some() { each } else { m.icon_w })
                .collect(),
            visible: n,
            more: false,
        };
    }
    if available >= least {
        return RowLayout {
            widths: rows.iter().map(|_| m.icon_w).collect(),
            visible: n,
            more: false,
        };
    }

    // Not even icon-only buttons fit. Keep as many as fit beside the chevron.
    let mut fit = 0;
    for k in 1..=n {
        let extra = if m.split.is_some_and(|s| s < k) {
            SECTION_W
        } else {
            0.0
        };
        let used = m.icon_w * k as f32 + m.gap * k as f32 + MORE_W + extra;
        if used > available {
            break;
        }
        fit = k;
    }
    RowLayout {
        widths: rows.iter().take(fit).map(|_| m.icon_w).collect(),
        visible: fit,
        more: true,
    }
}

pub(super) fn row_offsets(widths: &[f32], gap: f32, split: Option<usize>) -> Vec<f32> {
    let mut out = Vec::with_capacity(widths.len());
    let mut x = 0.0;
    for (i, w) in widths.iter().enumerate() {
        if split == Some(i) && i > 0 {
            x += SECTION_W;
        }
        out.push(x);
        x += w + gap;
    }
    out
}

/// Which shown button sits at `local` (logical pixels from the module's
/// start). The Quick Launch divider belongs to no button.
pub(super) fn index_at(
    offsets: &[f32],
    widths: &[f32],
    local: f32,
    gap: f32,
    split: Option<usize>,
) -> Option<usize> {
    for (i, (off, w)) in offsets.iter().zip(widths).enumerate() {
        if split == Some(i) && local < *off {
            return None;
        }
        if local < off + w + gap / 2.0 {
            return Some(i);
        }
    }
    // Past the last button is empty bar: no button there.
    None
}

// -------------------------------------------------------------- zoom -------

/// Largest factor a task button's icon grows by near the pointer.
pub(super) const ZOOM_MAX: f32 = 1.5;

/// Dock zoom: how much bigger each shown button gets along the bar and the
/// icon size it shows for the pointer at `local` logical pixels from the
/// module start.
/// `offsets` and `widths` are the resting layout of the shown buttons. The
/// bump follows a smooth curve and reaches no further than 1.7 button pitches.
/// Returns one (grow, icon) pair per shown button.
pub(super) fn zoom_at(
    local: f32,
    offsets: &[f32],
    widths: &[f32],
    icon: f32,
    max_icon: f32,
    gap: f32,
) -> Vec<(f32, f32)> {
    let reach = (icon + gap).max(1.0) * 1.7;
    offsets
        .iter()
        .zip(widths)
        .map(|(off, w)| {
            let center = off + w / 2.0;
            let t = (1.0 - (local - center).abs() / reach).clamp(0.0, 1.0);
            let bump = t * t * (3.0 - 2.0 * t);
            let want = (icon * (1.0 + (ZOOM_MAX - 1.0) * bump)).min(max_icon);
            let grow = (want - icon).max(0.0);
            (grow, (icon + grow).min(max_icon))
        })
        .collect()
}

/// Every shown button at rest, with no zoom growth.
pub(super) fn no_zoom(count: usize, icon: f32) -> Vec<(f32, f32)> {
    vec![(0.0, icon); count]
}

/// Place zoomed buttons: each grows about its resting center. Returns the
/// left offset and width of each shown button.
pub(super) fn zoomed(
    offsets: &[f32],
    widths: &[f32],
    zoom: &[(f32, f32)],
) -> (Vec<f32>, Vec<f32>) {
    offsets
        .iter()
        .zip(widths)
        .zip(zoom)
        .map(|((off, w), (grow, _))| (off - grow / 2.0, w + grow))
        .unzip()
}

// ------------------------------------------------------------ layout -------

/// Where every button goes: the shown ones on the bar, the rest behind the
/// chevron, and the Quick Launch divider when there is one.
pub(super) struct Layout {
    pub(super) widths: Vec<f32>,
    pub(super) offsets: Vec<f32>,
    pub(super) shown: Vec<usize>,
    pub(super) hidden: Vec<usize>,
    pub(super) hidden_pins: Vec<usize>,
    pub(super) more: bool,
    pub(super) quick_more: bool,
    pub(super) quick_more_x: f32,
    pub(super) section_x: f32,
    pub(super) show_section: bool,
}

/// Lay the rows out. With a saved Quick Launch width the pins fill that much
/// room and the open windows get the rest; pins that do not fit join the
/// overflow list with the windows that do not fit.
pub(super) fn layout_rows(
    rows: &[Row],
    available: f32,
    vertical: bool,
    m: Metrics,
    ql_width: f32,
) -> Layout {
    let n = rows.len();
    let split = m.split;
    if let Some(pins) = split {
        if ql_width > 0.0 && pins > 0 && pins < n {
            return layout_fixed(rows, pins, available, vertical, m, ql_width);
        }
    }
    let RowLayout {
        widths,
        visible,
        more,
    } = row_layout(rows, available, vertical, m);
    let offsets = row_offsets(&widths, m.gap, split);
    let shown: Vec<usize> = (0..visible).collect();
    let hidden: Vec<usize> = (visible..n).collect();
    // The divider shows when both sections have a button on the bar.
    let (section_x, show_section) = match split {
        Some(s) if s > 0 && s < visible && s < n => {
            let end = offsets[s - 1] + widths[s - 1];
            ((end + offsets[s]) / 2.0, true)
        }
        _ => (0.0, false),
    };
    Layout {
        widths,
        offsets,
        shown,
        hidden,
        hidden_pins: Vec::new(),
        more,
        quick_more: false,
        quick_more_x: 0.0,
        section_x,
        show_section,
    }
}

/// The shortest and longest the Quick Launch section may be, logical pixels.
pub(super) fn quick_width_bounds(available: f32, vertical: bool, m: Metrics) -> (f32, f32) {
    let icon = if vertical { VERTICAL_W } else { m.icon_w };
    // At least one pin, its Quick Launch chevron, and the divider.
    let min = icon + m.gap + MORE_W + SECTION_W;
    // Leave room at the end of the bar for the running chevron.
    let max = (available - SECTION_W - MORE_W).max(min);
    (min, max)
}

/// How many pins fit in `budget` logical pixels, each with the gap after it.
pub(super) fn pin_fit_count(pins: usize, budget: f32, pin_w: f32, pin_gap: f32) -> usize {
    let mut fit = 0;
    while fit < pins {
        let end = pin_w * (fit + 1) as f32 + pin_gap * fit as f32;
        if end > budget + 0.01 {
            break;
        }
        fit += 1;
    }
    fit
}

pub(super) fn layout_fixed(
    rows: &[Row],
    pins: usize,
    available: f32,
    vertical: bool,
    m: Metrics,
    ql_width: f32,
) -> Layout {
    let (min, max) = quick_width_bounds(available, vertical, m);
    let w = ql_width.clamp(min, max);
    let (pin_w, pin_gap) = if vertical {
        (VERTICAL_W, m.gap)
    } else {
        (m.icon_w, m.gap)
    };
    // The pins sit before the divider. When they do not all fit, the last
    // place before the divider is their own chevron, and the extra pins live
    // in a list of their own.
    let full_budget = (w - SECTION_W).max(0.0);
    let (fit_pins, quick_more) = if pin_fit_count(pins, full_budget, pin_w, pin_gap) == pins {
        (pins, false)
    } else {
        let budget = (full_budget - MORE_W - pin_gap).max(0.0);
        (pin_fit_count(pins, budget, pin_w, pin_gap), true)
    };
    // The open windows get what is left of the bar.
    let run_avail = (available - w).max(0.0);
    let run_rows = &rows[pins..];
    let run = row_layout(run_rows, run_avail, vertical, Metrics { split: None, ..m });
    let mut shown: Vec<usize> = (0..fit_pins).collect();
    shown.extend(pins..pins + run.visible);
    let hidden: Vec<usize> = (pins + run.visible..rows.len()).collect();
    let hidden_pins: Vec<usize> = (fit_pins..pins).collect();

    let mut widths = Vec::with_capacity(shown.len());
    let mut offsets = Vec::with_capacity(shown.len());
    for i in 0..fit_pins {
        offsets.push(i as f32 * (pin_w + pin_gap));
        widths.push(pin_w);
    }
    let run_offsets = row_offsets(&run.widths, m.gap, None);
    for (j, rw) in run.widths.iter().enumerate() {
        offsets.push(w + run_offsets[j]);
        widths.push(*rw);
    }
    let more = !hidden.is_empty();
    Layout {
        widths,
        offsets,
        shown,
        hidden,
        hidden_pins,
        more,
        quick_more,
        quick_more_x: w - SECTION_W - MORE_W,
        section_x: w - SECTION_W / 2.0,
        show_section: fit_pins > 0,
    }
}

/// Row index of the button that sits at `index` among the shown buttons.
pub(super) fn row_at(st: &State, index: usize) -> Option<usize> {
    st.shown.get(index).copied()
}

/// Position of the first shown open window, when the sections are split.
pub(super) fn split_shown(st: &State) -> Option<usize> {
    let s = st.split?;
    let pos = st.shown.iter().position(|r| *r >= s)?;
    (pos > 0).then_some(pos)
}
