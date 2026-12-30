//! Pure layout math. No Windows types in here, so it is unit-testable anywhere.
//!
//! Everything is computed along the panel's *main axis* (x for a horizontal
//! bar, y for a vertical one). The caller turns offset/length into rectangles.
//!
//! Rules:
//! * Three regions: start, center, end. Items inside a region are packed in
//!   order, separated by `spacing`.
//! * An item is either `Fixed(px)` or `Fill`. Fill items share whatever space
//!   is left in their region's span.
//! * If the center region contains a Fill item, it takes all the space between
//!   the start and end regions (the usual "task manager in the middle" setup).
//! * Otherwise the center region is centered on the panel, nudged only as far
//!   as needed to avoid overlapping start/end.
//! * Fill items in start/end expand toward the center region.
//!   Known limitation: if the center region is empty, put Fill in start or
//!   center, not end.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Fixed(i32),
    Fill,
}

impl Size {
    /// Scale a logical (96 dpi) size to device pixels.
    pub fn scaled(self, dpi: i32) -> Size {
        match self {
            Size::Fixed(v) => Size::Fixed(v * dpi / 96),
            Size::Fill => Size::Fill,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub name: String,
    pub size: Size,
    /// True for a "spacer" module: its size is a maximum, not a demand.
    pub spacer: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Regions {
    pub start: Vec<Item>,
    pub center: Vec<Item>,
    pub end: Vec<Item>,
}

#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    /// Panel length along the main axis, in px.
    pub length: i32,
    /// Padding at both ends of the panel, in px.
    pub padding: i32,
    /// Gap between items and between non-empty regions, in px.
    pub spacing: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub name: String,
    pub offset: i32,
    pub length: i32,
}

#[derive(Clone, Copy)]
enum Align {
    Start,
    End,
}

fn fixed_total(items: &[Item], spacing: i32) -> i32 {
    if items.is_empty() {
        return 0;
    }
    let sizes: i32 = items
        .iter()
        .map(|i| match i.size {
            Size::Fixed(v) => v.max(0),
            Size::Fill => 0,
        })
        .sum();
    sizes + spacing * (items.len() as i32 - 1)
}

fn has_fill(items: &[Item]) -> bool {
    items.iter().any(|i| i.size == Size::Fill)
}

/// A spacer with a fixed size: it takes its size only when there is room.
fn shrinkable_spacer(item: &Item) -> bool {
    item.spacer && matches!(item.size, Size::Fixed(_))
}

/// Trim spacers so they never push another module off the bar. Fixed modules
/// keep their full size. When there are fill modules, they and the spacers
/// each get a share of the free space.
fn fit_spacers(r: &Regions, m: Metrics) -> Regions {
    let mut out = r.clone();
    let mut spacers = 0i32;
    let mut fills = 0i32;
    let mut desired = 0i32;
    let mut fixed_other = 0i32;
    for list in [&r.start, &r.center, &r.end] {
        for item in list {
            match item.size {
                Size::Fill => fills += 1,
                Size::Fixed(v) if shrinkable_spacer(item) => {
                    spacers += 1;
                    desired += v.max(0);
                }
                Size::Fixed(v) => fixed_other += v.max(0),
            }
        }
    }
    if spacers == 0 || desired == 0 {
        return out;
    }
    let mut spacing = 0;
    for list in [&r.start, &r.center, &r.end] {
        if !list.is_empty() {
            spacing += m.spacing * (list.len() as i32 - 1);
        }
    }
    if !r.center.is_empty() {
        if !r.start.is_empty() {
            spacing += m.spacing;
        }
        if !r.end.is_empty() {
            spacing += m.spacing;
        }
    } else if !r.start.is_empty() && !r.end.is_empty() {
        spacing += m.spacing;
    }
    let length = m.length - 2 * m.padding - fixed_other - spacing;
    let free = length.max(0);
    let budget = if fills > 0 {
        (free as i64 * spacers as i64 / (spacers as i64 + fills as i64)) as i32
    } else {
        free
    };
    if desired <= budget {
        return out;
    }
    let mut allocated = 0i32;
    let mut seen = 0i32;
    for list in [&mut out.start, &mut out.center, &mut out.end] {
        for item in list.iter_mut() {
            if !shrinkable_spacer(item) {
                continue;
            }
            if let Size::Fixed(v) = item.size {
                let want = v.max(0);
                seen += want;
                let target = (budget as i64 * seen as i64 / desired as i64) as i32;
                let share = (target - allocated).clamp(0, want);
                allocated += share;
                item.size = Size::Fixed(share);
            }
        }
    }
    out
}

fn place_region(
    items: &[Item],
    span: (i32, i32),
    align: Align,
    spacing: i32,
    out: &mut Vec<Placed>,
) {
    if items.is_empty() {
        return;
    }
    let span_len = (span.1 - span.0).max(0);
    let fixed = fixed_total(items, spacing);
    let fills = items.iter().filter(|i| i.size == Size::Fill).count() as i32;
    let leftover = (span_len - fixed).max(0);
    let (fill_each, mut fill_rem) = if fills > 0 {
        (leftover / fills, leftover % fills)
    } else {
        (0, 0)
    };
    let total = if fills > 0 { fixed + leftover } else { fixed };
    let mut pos = match align {
        Align::Start => span.0,
        Align::End => (span.1 - total).max(span.0),
    };
    for item in items {
        let len = match item.size {
            Size::Fixed(v) => v.max(0),
            Size::Fill => {
                let extra = if fill_rem > 0 {
                    fill_rem -= 1;
                    1
                } else {
                    0
                };
                fill_each + extra
            }
        };
        // An item never draws past its region: a region that is too short
        // cuts the last item off instead of pushing it outside the bar.
        let len = len.min((span.1 - pos).max(0));
        out.push(Placed {
            name: item.name.clone(),
            offset: pos,
            length: len,
        });
        pos += len + spacing;
    }
}

pub fn compute(r: &Regions, m: Metrics) -> Vec<Placed> {
    let r = &fit_spacers(r, m);
    let lo = m.padding;
    let hi = (m.length - m.padding).max(lo);
    let gap = |items: &[Item]| if items.is_empty() { 0 } else { m.spacing };

    let s_w = fixed_total(&r.start, m.spacing);
    let e_w = fixed_total(&r.end, m.spacing);
    let c_w = fixed_total(&r.center, m.spacing);
    let (gs, ge) = (gap(&r.start), gap(&r.end));

    let (s_span, c_span, e_span) = if has_fill(&r.center) {
        let s = (lo, lo + s_w);
        let e = (hi - e_w, hi);
        let c = (s.1 + gs, (e.0 - ge).max(s.1 + gs));
        (s, c, e)
    } else if !r.center.is_empty() {
        let min_left = lo + s_w + gs;
        let max_left = hi - e_w - ge - c_w;
        let ideal = (m.length - c_w) / 2;
        if max_left < min_left {
            // Everything does not fit. Keep the end at the far edge and let
            // the center take the space that is left: a module clips its own
            // content (the task list shows its chevron) instead of pushing
            // the end off the bar.
            let e_start = (hi - e_w).max(lo);
            let c_end = (e_start - ge).max(min_left);
            ((lo, min_left - gs), (min_left, c_end), (e_start, hi))
        } else {
            let left = ideal.clamp(min_left, max_left);
            ((lo, left - gs), (left, left + c_w), (left + c_w + ge, hi))
        }
    } else {
        // No center: the start and the end share the whole bar. A fill item in
        // either one grows into the space between them, which is the usual case
        // for a task list put at the start or at the end of the bar.
        let gap = if r.start.is_empty() || r.end.is_empty() {
            0
        } else {
            m.spacing
        };
        let free = (hi - lo - s_w - e_w - gap).max(0);
        let fills_in = |items: &[Item]| items.iter().any(|i| i.size == Size::Fill);
        let (s_fill, e_fill) = (fills_in(&r.start), fills_in(&r.end));
        // Both fill: each gets half, so they meet in the middle.
        let (s_extra, e_extra) = match (s_fill, e_fill) {
            (true, true) => (free / 2, free - free / 2),
            (true, false) => (free, 0),
            (false, true) => (0, free),
            (false, false) => (0, 0),
        };
        let s = (lo, lo + s_w + s_extra);
        let e = ((hi - e_w - e_extra).max(s.1), hi);
        (s, (lo, lo), e)
    };

    let mut out = Vec::new();
    place_region(&r.start, s_span, Align::Start, m.spacing, &mut out);
    place_region(&r.center, c_span, Align::Start, m.spacing, &mut out);
    place_region(&r.end, e_span, Align::End, m.spacing, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, size: Size) -> Item {
        Item {
            name: name.into(),
            size,
            spacer: false,
        }
    }

    fn spacer(name: &str, size: i32) -> Item {
        Item {
            name: name.into(),
            size: Size::Fixed(size),
            spacer: true,
        }
    }

    fn get<'a>(p: &'a [Placed], name: &str) -> &'a Placed {
        p.iter().find(|x| x.name == name).unwrap()
    }

    const M: Metrics = Metrics {
        length: 1000,
        padding: 8,
        spacing: 6,
    };

    #[test]
    fn center_fill_takes_the_gap() {
        let r = Regions {
            start: vec![item("launcher", Size::Fixed(48))],
            center: vec![item("tasks", Size::Fill)],
            end: vec![
                item("tray", Size::Fixed(100)),
                item("clock", Size::Fixed(90)),
            ],
        };
        let p = compute(&r, M);
        assert_eq!(
            get(&p, "launcher"),
            &Placed {
                name: "launcher".into(),
                offset: 8,
                length: 48
            }
        );
        assert_eq!(get(&p, "tray").offset, 796);
        assert_eq!(get(&p, "clock").offset, 902);
        assert_eq!(get(&p, "clock").offset + get(&p, "clock").length, 992);
        let t = get(&p, "tasks");
        assert_eq!((t.offset, t.length), (62, 728)); // 62 .. 790
    }

    #[test]
    fn fixed_center_is_truly_centered() {
        let r = Regions {
            start: vec![item("a", Size::Fixed(48))],
            center: vec![item("clock", Size::Fixed(100))],
            end: vec![item("b", Size::Fixed(48))],
        };
        let p = compute(&r, M);
        assert_eq!(get(&p, "clock").offset, 450);
        assert_eq!(get(&p, "b").offset, 944);
    }

    #[test]
    fn fixed_center_is_pushed_by_wide_start() {
        let r = Regions {
            start: vec![item("wide", Size::Fixed(600))],
            center: vec![item("clock", Size::Fixed(100))],
            end: vec![],
        };
        let p = compute(&r, M);
        assert_eq!(get(&p, "clock").offset, 614);
    }

    #[test]
    fn two_fills_split_evenly_with_remainder() {
        let r = Regions {
            start: vec![],
            center: vec![item("a", Size::Fill), item("b", Size::Fill)],
            end: vec![],
        };
        let p = compute(
            &r,
            Metrics {
                length: 109,
                padding: 0,
                spacing: 0,
            },
        );
        assert_eq!(get(&p, "a").length + get(&p, "b").length, 109);
        assert_eq!(get(&p, "b").offset, get(&p, "a").length);
    }

    #[test]
    fn a_fill_at_the_end_takes_the_space_between() {
        // Nothing in the middle: the task list at the end grows across the bar.
        let r = Regions {
            start: vec![item("launcher", Size::Fixed(48))],
            center: vec![],
            end: vec![item("tasks", Size::Fill), item("clock", Size::Fixed(90))],
        };
        let p = compute(&r, M);
        assert_eq!(get(&p, "launcher").offset, 8);
        assert_eq!(
            (get(&p, "tasks").offset, get(&p, "tasks").length),
            (62, 834)
        );
        assert_eq!(get(&p, "clock").offset, 902);
    }

    #[test]
    fn a_fill_at_the_start_takes_the_space_between() {
        let r = Regions {
            start: vec![item("tasks", Size::Fill)],
            center: vec![],
            end: vec![item("clock", Size::Fixed(90))],
        };
        let p = compute(&r, M);
        assert_eq!((get(&p, "tasks").offset, get(&p, "tasks").length), (8, 888));
        assert_eq!(get(&p, "clock").offset, 902);
    }

    #[test]
    fn two_fills_outside_the_center_meet_in_the_middle() {
        let r = Regions {
            start: vec![item("a", Size::Fill)],
            center: vec![],
            end: vec![item("b", Size::Fill)],
        };
        let p = compute(&r, M);
        // 8..497 and 503..992, with one gap between them.
        assert_eq!((get(&p, "a").offset, get(&p, "a").length), (8, 489));
        assert_eq!((get(&p, "b").offset, get(&p, "b").length), (503, 489));
    }

    #[test]
    fn a_huge_spacer_does_not_push_fixed_modules_off_the_bar() {
        let r = Regions {
            start: vec![
                item("launcher", Size::Fixed(48)),
                spacer("spacer", 4000),
                item("clock", Size::Fixed(90)),
            ],
            center: vec![],
            end: vec![item("system", Size::Fixed(40))],
        };
        let p = compute(
            &r,
            Metrics {
                length: 600,
                padding: 8,
                spacing: 6,
            },
        );
        // The spacer shrinks to the room left after the fixed modules.
        assert_eq!(get(&p, "spacer").length, 388);
        assert_eq!(get(&p, "clock").length, 90);
        assert_eq!(get(&p, "clock").offset + 90, 546);
        assert_eq!(get(&p, "system").length, 40);
        assert_eq!(get(&p, "system").offset + 40, 592);
    }

    #[test]
    fn a_huge_spacer_leaves_a_fill_module_a_share() {
        let r = Regions {
            start: vec![item("launcher", Size::Fixed(48)), spacer("spacer", 4000)],
            center: vec![item("tasks", Size::Fill)],
            end: vec![item("clock", Size::Fixed(90))],
        };
        let p = compute(
            &r,
            Metrics {
                length: 600,
                padding: 8,
                spacing: 6,
            },
        );
        // One fill module and one spacer split the free space.
        assert_eq!(get(&p, "spacer").length, 214);
        assert_eq!(get(&p, "tasks").length, 214);
        assert_eq!(get(&p, "clock").length, 90);
        assert_eq!(get(&p, "clock").offset + 90, 592);
    }

    #[test]
    fn overflow_does_not_panic() {
        let r = Regions {
            start: vec![item("x", Size::Fixed(900))],
            center: vec![item("y", Size::Fill)],
            end: vec![item("z", Size::Fixed(900))],
        };
        let p = compute(&r, M);
        assert_eq!(p.len(), 3);
        assert!(get(&p, "y").length >= 0);
    }

    #[test]
    fn an_overflowing_center_keeps_the_end_on_the_bar() {
        // A dock that is shorter than its modules need: the task list in the
        // middle gets the room between the launcher and the end, and the end
        // stays on the bar instead of being pushed off the right edge.
        let r = Regions {
            start: vec![item("launcher", Size::Fixed(60))],
            center: vec![item("tasks", Size::Fixed(900))],
            end: vec![
                item("tray", Size::Fixed(130)),
                item("clock", Size::Fixed(90)),
            ],
        };
        let p = compute(
            &r,
            Metrics {
                length: 600,
                padding: 2,
                spacing: 2,
            },
        );
        let tasks = get(&p, "tasks");
        let tray = get(&p, "tray");
        let clock = get(&p, "clock");
        // The end sits against the right end: 600 - 2 - 90 - 2 - 130 = 376.
        assert_eq!(tray.offset, 376);
        assert_eq!(clock.offset + clock.length, 598);
        // The task list is clipped to the gap between the launcher and the end.
        assert_eq!(tasks.offset, 64);
        assert_eq!(tasks.offset + tasks.length, 374);
    }
}
