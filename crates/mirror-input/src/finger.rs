//! What an iPhone is told about a finger.
//!
//! A touch report has no field for the edge of the screen. iOS scrolls the app under such a
//! finger, but never takes it for a swipe home. The digitizer event names the edge.

use idevice::core_device::{DigitizerEdge, DigitizerEventType};

use crate::orientation::{PanelEdge, PanelPoint};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum FingerEvent {
    /// For the Universal HID service.
    Touch { contact: bool, point: PanelPoint },
    /// For the Indigo service. Both axes go from 0 to 1.
    Edge {
        phase: DigitizerEventType,
        edge: DigitizerEdge,
        point: (f64, f64),
    },
}

/// Keeps a finger with the service that it was put down through.
#[derive(Debug, Default)]
pub(crate) struct Finger {
    edge: Option<PanelEdge>,
}

impl Finger {
    /// `home` is the edge that a swipe home starts from, for a finger that landed there.
    pub fn down(&mut self, point: PanelPoint, home: Option<PanelEdge>) -> FingerEvent {
        self.edge = home;
        match home {
            // The swipe has to begin on the edge itself.
            Some(edge) => on_edge(DigitizerEventType::Start, edge, edge.nearest(point)),
            None => FingerEvent::Touch {
                contact: true,
                point,
            },
        }
    }

    /// A move, or the lift.
    pub fn next(&mut self, contact: bool, point: PanelPoint) -> FingerEvent {
        let edge = if contact { self.edge } else { self.edge.take() };
        match edge {
            Some(edge) if contact => on_edge(DigitizerEventType::Position, edge, point),
            Some(edge) => on_edge(DigitizerEventType::End, edge, point),
            None => FingerEvent::Touch { contact, point },
        }
    }
}

fn on_edge(phase: DigitizerEventType, edge: PanelEdge, (x, y): PanelPoint) -> FingerEvent {
    let part = |v: u16| f64::from(v) / f64::from(u16::MAX);
    FingerEvent::Edge {
        phase,
        edge: match edge {
            PanelEdge::Top => DigitizerEdge::Top,
            PanelEdge::Left => DigitizerEdge::Left,
            PanelEdge::Bottom => DigitizerEdge::Bottom,
            PanelEdge::Right => DigitizerEdge::Right,
        },
        point: (part(x), part(y)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use DigitizerEventType::{End, Position, Start};

    const MAX: u16 = u16::MAX;

    fn touch(contact: bool, point: PanelPoint) -> FingerEvent {
        FingerEvent::Touch { contact, point }
    }

    fn edge(phase: DigitizerEventType, edge: DigitizerEdge, point: (f64, f64)) -> FingerEvent {
        FingerEvent::Edge { phase, edge, point }
    }

    #[test]
    fn a_swipe_from_the_home_edge_is_a_digitizer_event_from_start_to_end() {
        let mut finger = Finger::default();
        let bottom = DigitizerEdge::Bottom;
        // It landed a little above the edge.
        let landed = finger.down((MAX, 64_000), Some(PanelEdge::Bottom));
        assert_eq!(landed, edge(Start, bottom, (1.0, 1.0)));
        let moved = finger.next(true, (MAX, 13_107));
        assert_eq!(moved, edge(Position, bottom, (1.0, 0.2)));
        let lifted = finger.next(false, (0, 0));
        assert_eq!(lifted, edge(End, bottom, (0.0, 0.0)));
    }

    #[test]
    fn every_other_finger_stays_a_touch_even_on_the_edge() {
        let mut finger = Finger::default();
        assert_eq!(finger.down((9, 9), None), touch(true, (9, 9)));
        assert_eq!(finger.next(true, (9, MAX)), touch(true, (9, MAX)));
        assert_eq!(finger.next(false, (9, MAX)), touch(false, (9, MAX)));
    }

    #[test]
    fn the_edge_is_forgotten_with_the_lift_and_with_the_next_finger() {
        let mut finger = Finger::default();
        finger.down((9, MAX), Some(PanelEdge::Bottom));
        finger.next(false, (9, 9));
        assert_eq!(finger.next(false, (9, 9)), touch(false, (9, 9)));

        finger.down((9, MAX), Some(PanelEdge::Bottom));
        assert_eq!(finger.down((9, 9), None), touch(true, (9, 9)));
        assert_eq!(finger.next(true, (9, 8)), touch(true, (9, 8)));
    }

    #[test]
    fn in_landscape_the_swipe_starts_on_a_side_of_the_panel() {
        let mut finger = Finger::default();
        for (side, name, start) in [
            (PanelEdge::Left, DigitizerEdge::Left, 0.0),
            (PanelEdge::Right, DigitizerEdge::Right, 1.0),
            // Upside down, for completeness.
            (PanelEdge::Top, DigitizerEdge::Top, 0.0),
        ] {
            let FingerEvent::Edge { phase, edge, point } =
                finger.down((30_000, 30_000), Some(side))
            else {
                panic!("a plain touch from {side:?}");
            };
            assert_eq!((phase, edge), (Start, name));
            let across = if side == PanelEdge::Top {
                point.1
            } else {
                point.0
            };
            assert_eq!(across, start, "{side:?}");
        }
    }
}
