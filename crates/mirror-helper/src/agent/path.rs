//! SVG path data to the strokes of one finger.

use mirror_input::Area;

/// 0..=1 of the visible picture.
pub type Point = (f64, f64);
/// Every one lifts and lands again.
pub type Strokes = Vec<Vec<Point>>;

const MAX_POINTS: usize = 20_000;
/// How far a straight piece may be from its curve, in fractions of the picture.
const TOLERANCE: f64 = 0.0005;
const COMMANDS: &str = "It takes M, L, H, V, C, S, Q, T and Z, absolute or relative.";

/// `view_box` is `[x, y, width, height]` in the coordinates of the path. Its corners land on
/// the corners of `frame`. What reaches over an edge stays on that edge.
/// Curves are flattened. The error is a sentence for whoever wrote the path.
pub fn strokes(path: &str, view_box: [f64; 4], frame: Area) -> Result<Strokes, String> {
    let mut reader = Reader(path.as_bytes());
    let mut pen = Pen::new(Mapping::new(view_box, frame)?);
    while let Some(letter) = reader.command()? {
        let mut letter = letter;
        loop {
            pen.follow(letter, &mut reader)?;
            if letter.eq_ignore_ascii_case(&'Z') || !reader.has_number() {
                break;
            }
            // More pairs after a move are lines.
            letter = match letter {
                'M' => 'L',
                'm' => 'l',
                other => other,
            };
        }
    }
    match pen.strokes.is_empty() {
        true => Err("The path draws nothing.".into()),
        false => Ok(pen.strokes),
    }
}

struct Mapping {
    view_box: [f64; 4],
    frame: Area,
}

impl Mapping {
    fn new(view_box: [f64; 4], frame: Area) -> Result<Self, String> {
        let [_, _, width, height] = view_box;
        if !view_box.iter().all(|n| n.is_finite()) || width <= 0.0 || height <= 0.0 {
            return Err(
                "view_box is [x, y, width, height], with a width and a height above 0.".into(),
            );
        }
        let Area(left, top, right, bottom) = frame;
        let on_screen = [left, top, right, bottom]
            .iter()
            .all(|edge| (0.0..=1.0).contains(edge));
        if !on_screen || frame.is_empty() {
            return Err(
                "frame is [left, top, right, bottom], each from 0 to 1 of the screen.".into(),
            );
        }
        Ok(Self { view_box, frame })
    }

    /// Not yet kept inside, or curves would bend at the edge.
    fn place(&self, (x, y): Point) -> Result<Point, String> {
        let [left, top, width, height] = self.view_box;
        let place = (
            self.frame.0 + (x - left) / width * (self.frame.2 - self.frame.0),
            self.frame.1 + (y - top) / height * (self.frame.3 - self.frame.1),
        );
        match place.0.is_finite() && place.1.is_finite() {
            true => Ok(place),
            false => Err("A number in the path is too large.".into()),
        }
    }

    /// Where a straight piece crosses the edges of the frame, or the lines they are on.
    fn crossings(&self, from: Point, to: Point) -> Vec<Point> {
        let Area(left, top, right, bottom) = self.frame;
        let way = (to.0 - from.0, to.1 - from.1);
        let mut parts = vec![
            (left - from.0) / way.0,
            (right - from.0) / way.0,
            (top - from.1) / way.1,
            (bottom - from.1) / way.1,
        ];
        parts.retain(|part| 0.0 < *part && *part < 1.0);
        parts.sort_by(f64::total_cmp);
        let point = |part| (from.0 + way.0 * part, from.1 + way.1 * part);
        parts.into_iter().map(point).collect()
    }

    fn keep_inside(&self, (x, y): Point) -> Point {
        (
            x.clamp(self.frame.0, self.frame.2),
            y.clamp(self.frame.1, self.frame.3),
        )
    }
}

/// The last control point, which S and T continue from.
enum Handle {
    Cubic(Point),
    Quadratic(Point),
}

/// Positions are those of the path, except in `strokes`.
struct Pen {
    mapping: Mapping,
    /// `None` before the first move.
    at: Option<Point>,
    /// Where Z goes back to.
    start: Point,
    handle: Option<Handle>,
    /// Whether the last stroke goes on.
    down: bool,
    strokes: Strokes,
    /// The last point of it, before it was kept inside.
    place: Point,
    points: usize,
}

impl Pen {
    fn new(mapping: Mapping) -> Self {
        Self {
            mapping,
            at: None,
            start: (0.0, 0.0),
            handle: None,
            down: false,
            strokes: Vec::new(),
            place: (0.0, 0.0),
            points: 0,
        }
    }

    /// One command with one set of its numbers.
    fn follow(&mut self, letter: char, reader: &mut Reader) -> Result<(), String> {
        let command = letter.to_ascii_uppercase();
        let at = match (self.at, command) {
            (Some(at), _) => at,
            (None, 'M') => (0.0, 0.0),
            (None, _) => return Err("The path has to begin with M.".into()),
        };
        let origin = match letter.is_ascii_lowercase() {
            true => at,
            false => (0.0, 0.0),
        };
        let mut point = || -> Result<Point, String> {
            let (x, y) = (reader.number()?, reader.number()?);
            Ok((origin.0 + x, origin.1 + y))
        };
        let handle = self.handle.take();
        match command {
            'M' => {
                self.start = point()?;
                self.at = Some(self.start);
                self.down = false;
                Ok(())
            }
            'Z' => {
                self.line(at, self.start)?;
                self.down = false;
                Ok(())
            }
            'L' => self.line(at, point()?),
            'H' => self.line(at, (origin.0 + reader.number()?, at.1)),
            'V' => self.line(at, (at.0, origin.1 + reader.number()?)),
            'C' => self.cubic(at, point()?, point()?, point()?),
            'S' => {
                let first = match handle {
                    Some(Handle::Cubic(control)) => mirror(control, at),
                    _ => at,
                };
                self.cubic(at, first, point()?, point()?)
            }
            'Q' => self.quadratic(at, point()?, point()?),
            'T' => {
                let control = match handle {
                    Some(Handle::Quadratic(control)) => mirror(control, at),
                    _ => at,
                };
                self.quadratic(at, control, point()?)
            }
            'A' => Err("Arcs (A) are not supported. Write the arc with C.".into()),
            _ => Err(format!(
                "{letter} is not a command of this path. {COMMANDS}"
            )),
        }
    }

    fn line(&mut self, from: Point, to: Point) -> Result<(), String> {
        self.at = Some(to);
        self.land(from)?;
        let to = self.mapping.place(to)?;
        self.go(to)
    }

    fn cubic(&mut self, from: Point, a: Point, b: Point, to: Point) -> Result<(), String> {
        self.at = Some(to);
        self.handle = Some(Handle::Cubic(b));
        self.land(from)?;
        let curve = [
            self.mapping.place(from)?,
            self.mapping.place(a)?,
            self.mapping.place(b)?,
            self.mapping.place(to)?,
        ];
        let pieces = pieces(curve)?;
        for i in 1..=pieces {
            self.go(on_curve(curve, f64::from(i) / f64::from(pieces)))?;
        }
        Ok(())
    }

    /// The same curve as a cubic one.
    fn quadratic(&mut self, from: Point, control: Point, to: Point) -> Result<(), String> {
        let near = |end: Point| {
            (
                end.0 + (control.0 - end.0) * 2.0 / 3.0,
                end.1 + (control.1 - end.1) * 2.0 / 3.0,
            )
        };
        self.cubic(from, near(from), near(to), to)?;
        self.handle = Some(Handle::Quadratic(control));
        Ok(())
    }

    fn land(&mut self, at: Point) -> Result<(), String> {
        if self.down {
            return Ok(());
        }
        self.down = true;
        self.strokes.push(Vec::new());
        let at = self.mapping.place(at)?;
        self.add(at)
    }

    /// Straight on. Without a point on the edge that it crosses, the part inside would lean
    /// towards where its end is kept.
    fn go(&mut self, to: Point) -> Result<(), String> {
        for crossing in self.mapping.crossings(self.place, to) {
            self.keep(crossing);
        }
        self.add(to)
    }

    fn add(&mut self, place: Point) -> Result<(), String> {
        self.points += 1;
        if self.points > MAX_POINTS {
            return Err(too_many());
        }
        self.place = place;
        self.keep(place);
        Ok(())
    }

    fn keep(&mut self, place: Point) {
        let place = self.mapping.keep_inside(place);
        if let Some(stroke) = self.strokes.last_mut() {
            stroke.push(place);
        }
    }
}

fn too_many() -> String {
    format!("The path has more than {MAX_POINTS} points. Split the drawing.")
}

fn mirror(control: Point, at: Point) -> Point {
    (2.0 * at.0 - control.0, 2.0 * at.1 - control.1)
}

/// Straight pieces that stay within `TOLERANCE`: a cubic curve is at most
/// 3/4 of its largest second difference, over the square of their number, away from them.
fn pieces(curve: [Point; 4]) -> Result<u32, String> {
    let bend =
        |a: Point, b: Point, c: Point| f64::hypot(a.0 - 2.0 * b.0 + c.0, a.1 - 2.0 * b.1 + c.1);
    let bend = bend(curve[0], curve[1], curve[2]).max(bend(curve[1], curve[2], curve[3]));
    let pieces = (0.75 * bend / TOLERANCE).sqrt().ceil().max(1.0);
    match pieces <= MAX_POINTS as f64 {
        true => Ok(pieces as u32),
        false => Err(too_many()),
    }
}

fn on_curve([p, a, b, q]: [Point; 4], t: f64) -> Point {
    let s = 1.0 - t;
    let weights = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
    let mix = |p: f64, a: f64, b: f64, q: f64| {
        weights[0] * p + weights[1] * a + weights[2] * b + weights[3] * q
    };
    (mix(p.0, a.0, b.0, q.0), mix(p.1, a.1, b.1, q.1))
}

/// What is left to read. Numbers may touch each other wherever that is clear: `.5.5-1`.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    /// `None` at the end.
    fn command(&mut self) -> Result<Option<char>, String> {
        self.skip_space();
        let Some(&next) = self.0.first() else {
            return Ok(None);
        };
        if !next.is_ascii_alphabetic() {
            let rest = String::from_utf8_lossy(self.0);
            let rest: String = rest.chars().take(12).collect();
            return Err(format!("There is no command before “{rest}”. {COMMANDS}"));
        }
        self.0 = &self.0[1..];
        Ok(Some(next.into()))
    }

    fn has_number(&mut self) -> bool {
        self.skip_space();
        let next = self.0.first();
        next.is_some_and(|b| b.is_ascii_digit() || b"+-.".contains(b))
    }

    fn number(&mut self) -> Result<f64, String> {
        self.skip_space();
        let (text, rest) = self.0.split_at(number_length(self.0));
        self.0 = rest;
        let number: f64 = std::str::from_utf8(text)
            .ok()
            .and_then(|text| text.parse().ok())
            .ok_or("A command of the path has too few numbers.")?;
        match number.is_finite() {
            true => Ok(number),
            false => Err("A number in the path is too large.".into()),
        }
    }

    fn skip_space(&mut self) {
        let space = |b: &u8| b.is_ascii_whitespace() || *b == b',';
        let count = self.0.iter().take_while(|b| space(b)).count();
        self.0 = &self.0[count..];
    }
}

/// Zero when no number starts here.
fn number_length(text: &[u8]) -> usize {
    let digits = |from: usize| {
        text[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let sign = |at: usize| usize::from(matches!(text.get(at), Some(b'+' | b'-')));
    let mut end = sign(0);
    let whole = digits(end);
    end += whole;
    if text.get(end) == Some(&b'.') {
        let part = digits(end + 1);
        if whole + part == 0 {
            return 0;
        }
        end += 1 + part;
    } else if whole == 0 {
        return 0;
    }
    if matches!(text.get(end), Some(b'e' | b'E')) {
        let from = end + 1 + sign(end + 1);
        let power = digits(from);
        if power > 0 {
            end = from + power;
        }
    }
    end
}

#[cfg(test)]
mod tests {
    use super::*;

    const HUNDRED: [f64; 4] = [0.0, 0.0, 100.0, 100.0];
    const SCREEN: Area = Area(0.0, 0.0, 1.0, 1.0);

    fn draw(path: &str) -> Strokes {
        strokes(path, HUNDRED, SCREEN).unwrap_or_else(|error| panic!("{path}: {error}"))
    }

    fn refused(path: &str) -> String {
        strokes(path, HUNDRED, SCREEN).expect_err(path)
    }

    /// In the coordinates of the path, rounded.
    fn corners(path: &str) -> Vec<Vec<(i64, i64)>> {
        let whole = |n: f64| (n * 100.0).round() as i64;
        let stroke = |line: &Vec<Point>| line.iter().map(|p| (whole(p.0), whole(p.1))).collect();
        draw(path).iter().map(stroke).collect()
    }

    #[test]
    fn lines_absolute_and_relative() {
        let square = vec![vec![(10, 10), (30, 10), (30, 40), (10, 40), (10, 10)]];
        for path in [
            "M10 10 L30 10 L30 40 L10 40 Z",
            "M10 10 30 10 30 40 10 40Z",
            "m10,10 l20,0 l0,30 l-20,0 z",
            "m 10 10 20 0 0 30 -20 0 z",
            "M10 10H30V40H10Z",
            "M10 10h20v30h-20z",
            "  M\n10 , 10\tL 3e1,1.0E+1 l0 30-20 0 Z ",
        ] {
            assert_eq!(corners(path), square, "{path}");
        }
    }

    #[test]
    fn numbers_may_touch_each_other() {
        let read = |text: &str| {
            let mut reader = Reader(text.as_bytes());
            let mut numbers = Vec::new();
            while reader.has_number() {
                numbers.push(reader.number().unwrap());
            }
            numbers
        };
        assert_eq!(read("1.5.5-.5+2-3"), [1.5, 0.5, -0.5, 2.0, -3.0]);
        assert_eq!(read("1e2-1E-1,2.e+1 7."), [100.0, -0.1, 20.0, 7.0]);
        assert_eq!(
            corners("M10-0L+20+30 5.e0-0"),
            [[(10, 0), (20, 30), (5, 0)]]
        );
    }

    #[test]
    fn every_subpath_is_a_stroke_of_its_own() {
        let two = vec![vec![(0, 0), (10, 0)], vec![(50, 50), (60, 50)]];
        assert_eq!(corners("M0 0 L10 0 M50 50 L60 50"), two);
        assert_eq!(corners("M0 0 h10 m40 50 h10"), two);
        // A move with nothing after it draws nothing.
        assert_eq!(corners("M9 9 M0 0 L10 0 M50 50 L60 50 M7 7"), two);
        // After Z the pen is where the subpath began.
        let after = vec![vec![(10, 10), (20, 10), (10, 10)], vec![(10, 10), (10, 30)]];
        assert_eq!(corners("M10 10 h10 z v20"), after);
        assert_eq!(corners("M10 10 h10 z m0 0 v20"), after);
        // A dot.
        assert_eq!(corners("M10 10 Z"), [[(10, 10), (10, 10)]]);
    }

    #[test]
    fn curves_begin_and_end_where_they_say_and_pass_through_their_middle() {
        for (path, middle, end) in [
            ("M0 0 C0 100 100 100 100 0", (50.0, 75.0), (100.0, 0.0)),
            ("m0 0 c0 100 100 100 100 0", (50.0, 75.0), (100.0, 0.0)),
            ("M0 0 Q50 100 100 0", (50.0, 50.0), (100.0, 0.0)),
            ("M0 0 q50 100 100 0", (50.0, 50.0), (100.0, 0.0)),
        ] {
            let strokes = draw(path);
            let line = &strokes[0];
            assert_eq!(line[0], (0.0, 0.0), "{path}");
            let last = line.last().unwrap();
            assert!((last.0 - end.0 / 100.0).abs() < 1e-9, "{path}: {last:?}");
            assert!((last.1 - end.1 / 100.0).abs() < 1e-9, "{path}: {last:?}");
            let nearest = line
                .iter()
                .map(|p| f64::hypot(p.0 - middle.0 / 100.0, p.1 - middle.1 / 100.0))
                .fold(f64::MAX, f64::min);
            assert!(nearest < 0.02, "{path}: {nearest}");
            assert!((5..100).contains(&line.len()), "{path}: {}", line.len());
        }
    }

    #[test]
    fn flattened_curves_stay_close_to_the_true_ones() {
        let curve = [(0.0, 0.0), (0.0, 1.0), (1.0, 1.0), (1.0, 0.0)];
        let line = &draw("M0 0 C0 100 100 100 100 0")[0];
        for i in 0..=1000 {
            let p = on_curve(curve, f64::from(i) / 1000.0);
            let away = line
                .windows(2)
                .map(|piece| distance(p, piece[0], piece[1]))
                .fold(f64::MAX, f64::min);
            assert!(away <= TOLERANCE, "{away} at {p:?}");
        }
    }

    fn distance(p: Point, a: Point, b: Point) -> f64 {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let t = ((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy);
        let t = t.clamp(0.0, 1.0);
        f64::hypot(p.0 - a.0 - t * dx, p.1 - a.1 - t * dy)
    }

    fn assert_same(a: &str, b: &str) {
        let (a, b) = (draw(a), draw(b));
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().flatten().zip(b.iter().flatten()) {
            assert!(f64::hypot(a.0 - b.0, a.1 - b.1) < 1e-9, "{a:?} {b:?}");
        }
    }

    #[test]
    fn smooth_curves_continue_the_last_one() {
        assert_same(
            "M0 50 C0 0 30 0 50 50 S90 90 100 50",
            "M0 50 C0 0 30 0 50 50 C70 100 90 90 100 50",
        );
        assert_same(
            "M0 50 c0 -50 30 -50 50 0 s40 40 50 0",
            "M0 50 C0 0 30 0 50 50 C70 100 90 90 100 50",
        );
        assert_same(
            "M0 50 Q25 0 50 50 T100 50",
            "M0 50 Q25 0 50 50 Q75 100 100 50",
        );
        assert_same(
            "M0 50 q25 -50 50 0 t50 0",
            "M0 50 Q25 0 50 50 Q75 100 100 50",
        );
        // Only after a curve of the same kind.
        assert_same(
            "M0 50 L50 50 S90 90 100 50",
            "M0 50 L50 50 C50 50 90 90 100 50",
        );
        assert_same(
            "M0 50 Q25 0 50 50 S90 90 100 50",
            "M0 50 Q25 0 50 50 C50 50 90 90 100 50",
        );
        assert_same(
            "M0 50 C0 0 30 0 50 50 T100 0",
            "M0 50 C0 0 30 0 50 50 Q50 50 100 0",
        );
    }

    #[test]
    fn the_view_box_fills_the_frame_and_nothing_leaves_it() {
        let frame = Area(0.2, 0.3, 0.6, 0.9);
        let map = |path: &str| strokes(path, [-10.0, 10.0, 20.0, 40.0], frame).unwrap();
        let near = |a: Point, b: Point| f64::hypot(a.0 - b.0, a.1 - b.1) < 1e-9;
        let line = &map("M-10 10 L10 50 L0 30")[0];
        assert!(near(line[0], (0.2, 0.3)) && near(line[1], (0.6, 0.9)));
        assert!(near(*line.last().unwrap(), (0.4, 0.6)), "{line:?}");
        for path in [
            "M-500 -500 L900 900 L0 30",
            "M0 30 C-900 900 900 -900 0 30",
            "M0 30 Q1000 30 0 30",
        ] {
            for (x, y) in map(path).into_iter().flatten() {
                assert!((0.2..=0.6).contains(&x), "{path}: {x}");
                assert!((0.3..=0.9).contains(&y), "{path}: {y}");
            }
        }
    }

    /// Only the part that is outside stays on the edge.
    #[test]
    fn a_line_over_the_edge_keeps_its_direction_inside() {
        for (path, places) in [
            ("M50 50 L1000 100", vec![(50, 50), (100, 53), (100, 100)]),
            // The same line as a curve.
            (
                "M50 50 C250 50 450 50 650 50",
                vec![(50, 50), (100, 50), (100, 50)],
            ),
            // Through a corner.
            (
                "M50 50 L150 150",
                vec![(50, 50), (100, 100), (100, 100), (100, 100)],
            ),
            // In at the left, out at the top.
            (
                "M-50 50 L150 -50",
                vec![(0, 50), (0, 25), (50, 0), (100, 0), (100, 0)],
            ),
            // Past it.
            ("M-50 20 V80", vec![(0, 20), (0, 80)]),
            (
                "M50 -10 V110 z",
                [vec![(50, 0); 2], vec![(50, 100); 3], vec![(50, 0); 2]].concat(),
            ),
        ] {
            assert_eq!(corners(path), [places], "{path}");
        }
        let huge = draw("M-1e308 50 L1e308 50");
        assert_eq!(huge[0].first(), Some(&(0.0, 0.5)));
        assert_eq!(huge[0].last(), Some(&(1.0, 0.5)));
    }

    #[test]
    fn what_cannot_be_drawn_is_refused_with_a_reason() {
        for (path, reason) in [
            ("", "draws nothing"),
            ("  ,, ", "draws nothing"),
            ("M10 10", "draws nothing"),
            ("M10 10 M20 20", "draws nothing"),
            ("L10 10", "begin with M"),
            ("Z", "begin with M"),
            ("10 10", "no command"),
            ("M0 0 L10 10 A5 5 0 0 1 20 20", "Arcs"),
            ("M0 0 a5 5 0 0 1 20 20", "Arcs"),
            ("M0 0 B10 10", "not a command"),
            ("M0 0 L10 10 é", "no command"),
            ("M0 0 L10", "too few"),
            ("M0 0 L10 10 20", "too few"),
            ("M0 0 C1 1 2 2", "too few"),
            ("M0 0 L- 5", "too few"),
            ("M0 0 Z 5 5", "no command"),
            ("M0 0 LNaN 5", "too few"),
            ("M0 0 L1e999 5", "too large"),
            ("M0 0 L1e308 0 l1e308 0", "too large"),
            ("M0 0 C1e308 0 -1e308 0 0 1e308", "more than 20000"),
        ] {
            let error = refused(path);
            assert!(error.contains(reason), "{path}: {error}");
        }
    }

    #[test]
    fn at_most_twenty_thousand_points() {
        let zigzag = |points: usize| {
            let pairs = (1..points).map(|i| format!(" {} {}", i % 100, i % 7));
            format!("M0 0 L{}", pairs.collect::<String>())
        };
        assert_eq!(draw(&zigzag(MAX_POINTS))[0].len(), MAX_POINTS);
        assert!(refused(&zigzag(MAX_POINTS + 1)).contains("more than 20000"));
        let curls = format!("M0 0 C{}", " 0 9999 100 -9999 100 0".repeat(200));
        assert!(refused(&curls).contains("more than 20000"));
    }

    #[test]
    fn a_view_box_or_a_frame_without_a_size_is_refused() {
        let line = "M0 0 L1 1";
        for view_box in [
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, -1.0],
            [f64::NAN, 0.0, 1.0, 1.0],
            [0.0, 0.0, f64::INFINITY, 1.0],
        ] {
            let error = strokes(line, view_box, SCREEN).unwrap_err();
            assert!(error.contains("view_box"), "{view_box:?}");
        }
        for frame in [
            Area(0.0, 0.0, 0.0, 1.0),
            Area(0.6, 0.0, 0.4, 1.0),
            Area(-0.1, 0.0, 1.0, 1.0),
            Area(0.0, 0.0, 1.0, 1.1),
            Area(0.0, f64::NAN, 1.0, 1.0),
        ] {
            let error = strokes(line, HUNDRED, frame).unwrap_err();
            assert!(error.contains("frame"), "{frame:?}");
        }
    }
}
