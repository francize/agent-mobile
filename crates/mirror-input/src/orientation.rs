//! Coordinates of the visible frame to coordinates of the panel.
//! The touch panel always reports in the phone's native portrait orientation.

use std::time::Duration;

use tokio::time::{Instant, sleep};

/// Panel position, 0..=65535 on both axes, origin at the top left in portrait.
pub(crate) type PanelPoint = (u16, u16);

const SETTLE_WINDOW: Duration = Duration::from_secs(3);
const SETTLE_PAUSE: Duration = Duration::from_millis(200);

/// Named by where the top edge of the phone points on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Orientation {
    Up,
    Down,
    Left,
    Right,
}

/// An edge of the panel, named as in portrait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PanelEdge {
    Top,
    Left,
    Bottom,
    Right,
}

impl PanelEdge {
    pub fn nearest(self, (x, y): PanelPoint) -> PanelPoint {
        match self {
            Self::Top => (x, 0),
            Self::Left => (0, y),
            Self::Bottom => (x, u16::MAX),
            Self::Right => (u16::MAX, y),
        }
    }
}

impl Orientation {
    /// `x` and `y` must be within 0..=1.
    pub fn to_panel(self, x: f64, y: f64) -> PanelPoint {
        let (px, py) = match self {
            Self::Up => (x, y),
            Self::Down => (1.0 - x, 1.0 - y),
            Self::Left => (1.0 - y, x),
            Self::Right => (y, 1.0 - x),
        };
        let scale = |v: f64| (v * f64::from(u16::MAX)).round() as u16;
        (scale(px), scale(py))
    }

    /// Where the bottom of the visible frame is.
    pub fn bottom(self) -> PanelEdge {
        match self {
            Self::Up => PanelEdge::Bottom,
            Self::Down => PanelEdge::Top,
            Self::Left => PanelEdge::Left,
            Self::Right => PanelEdge::Right,
        }
    }

    pub fn is_landscape(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

pub(crate) fn in_frame(x: f64, y: f64) -> bool {
    (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)
}

/// Which way a landscape frame is turned. SpringBoard can lag behind the first rotated
/// frame, so `ask` repeats until the answer is a landscape one.
pub(crate) async fn settle<F>(mut ask: impl FnMut() -> F) -> Orientation
where
    F: Future<Output = Option<Orientation>>,
{
    let deadline = Instant::now() + SETTLE_WINDOW;
    loop {
        match ask().await {
            Some(answer) if answer.is_landscape() => return answer,
            _ if Instant::now() >= deadline => {
                tracing::warn!("no landscape direction from SpringBoard, assuming top left");
                return Orientation::Left;
            }
            _ => sleep(SETTLE_PAUSE).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: u16 = u16::MAX;

    #[test]
    fn corners_of_the_frame_reach_the_right_corner_of_the_panel() {
        // Visible corners in reading order: top left, top right, bottom left, bottom right.
        let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)];
        let cases = [
            (Orientation::Up, [(0, 0), (MAX, 0), (0, MAX), (MAX, MAX)]),
            (Orientation::Down, [(MAX, MAX), (0, MAX), (MAX, 0), (0, 0)]),
            (Orientation::Left, [(MAX, 0), (MAX, MAX), (0, 0), (0, MAX)]),
            (Orientation::Right, [(0, MAX), (0, 0), (MAX, MAX), (MAX, 0)]),
        ];
        for (orientation, expected) in cases {
            let panel = corners.map(|(x, y)| orientation.to_panel(x, y));
            assert_eq!(panel, expected, "{orientation:?}");
        }
    }

    #[test]
    fn a_point_off_centre_keeps_its_place() {
        let at = |o: Orientation| o.to_panel(0.25, 0.1);
        let part = |v: f64| (v * f64::from(MAX)).round() as u16;
        assert_eq!(at(Orientation::Up), (part(0.25), part(0.1)));
        assert_eq!(at(Orientation::Down), (part(0.75), part(0.9)));
        assert_eq!(at(Orientation::Left), (part(0.9), part(0.25)));
        assert_eq!(at(Orientation::Right), (part(0.1), part(0.75)));
    }

    #[test]
    fn the_bottom_edge_is_where_the_bottom_of_the_frame_lands() {
        for orientation in [
            Orientation::Up,
            Orientation::Down,
            Orientation::Left,
            Orientation::Right,
        ] {
            let edge = orientation.bottom();
            for x in [0.0, 0.25, 1.0] {
                let low = orientation.to_panel(x, 1.0);
                assert_eq!(edge.nearest(low), low, "{orientation:?}");
                // Straight down from inside.
                let above = orientation.to_panel(x, 0.9);
                assert_eq!(edge.nearest(above), low, "{orientation:?}");
            }
        }
    }

    #[test]
    fn only_finite_points_inside_the_frame_are_accepted() {
        assert!(in_frame(0.0, 1.0));
        let bad = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.001, 1.001];
        for v in bad {
            assert!(!in_frame(v, 0.5), "{v}");
            assert!(!in_frame(0.5, v), "{v}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn settle_waits_until_springboard_agrees() {
        let mut answers = vec![None, Some(Orientation::Up), Some(Orientation::Right)].into_iter();
        let found = settle(|| std::future::ready(answers.next().flatten())).await;
        assert_eq!(found, Orientation::Right);
    }

    #[tokio::test(start_paused = true)]
    async fn settle_gives_up_after_its_window() {
        let start = Instant::now();
        let found = settle(|| std::future::ready(Some(Orientation::Up))).await;
        assert_eq!(found, Orientation::Left);
        assert!(start.elapsed() <= SETTLE_WINDOW + SETTLE_PAUSE);
    }
}
