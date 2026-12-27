use eframe::egui::{Pos2, Rect, Vec2, vec2};

const CLEARANCE: f32 = 3.0;

/// Finds places for labels, most important first, so that none covers another or leaves the view.
#[derive(Clone, Debug)]
pub struct Labels {
    area: Rect,
    taken: Vec<Rect>,
    leaders: Vec<Segment>,
    route: Vec<Segment>,
    shadow: Vec<Segment>,
}

pub type Segment = [Pos2; 2];

impl Labels {
    const DISTANCES: [f32; 4] = [12.0, 24.0, 40.0, 60.0];

    pub fn new(area: Rect) -> Self {
        Self {
            area: area.shrink(CLEARANCE),
            taken: Vec::new(),
            leaders: Vec::new(),
            route: Vec::new(),
            shadow: Vec::new(),
        }
    }

    /// Prefers places beside this route and its shadow, where the aircraft does not pass.
    pub fn spare(&mut self, route: Vec<Segment>, shadow: Vec<Segment>) {
        self.route = route;
        self.shadow = shadow;
    }

    /// Keeps labels away from something that is drawn anyway.
    pub fn avoid(&mut self, rect: Rect) {
        self.taken.push(rect);
    }

    /// Takes a place if nothing else is there.
    pub fn claim(&mut self, rect: Rect) -> bool {
        let is_free = self.is_free(rect);
        if is_free {
            self.taken.push(rect);
        }
        is_free
    }

    /// Puts a label beside a point, on the preferred side if that is as good as the others.
    pub fn beside(&mut self, point: Pos2, size: Vec2, prefers_right: bool) -> Option<Rect> {
        if !self.area.contains(point) {
            return None;
        }
        let side = if prefers_right { 1.0 } else { -1.0 };
        let directions = [
            vec2(side, -0.5),
            vec2(side, 0.5),
            vec2(-side, -0.5),
            vec2(-side, 0.5),
            vec2(0.0, -1.0),
            vec2(0.0, 1.0),
            vec2(side, -1.5),
            vec2(side, 1.5),
            vec2(-side, -1.5),
            vec2(-side, 1.5),
        ];
        let places = Self::DISTANCES.into_iter().flat_map(|distance| {
            directions.map(|direction| {
                let half = size * 0.5;
                let center = point + direction * distance + half * direction_sign(direction);
                Rect::from_center_size(center, size)
            })
        });
        let reach = Rect::from_center_size(point, (size + Vec2::splat(100.0)) * 2.0);
        let near = |lines: &[Segment]| -> Vec<Segment> {
            let lines = lines.iter().copied();
            lines
                .filter(|&[from, to]| Rect::from_two_pos(from, to).intersects(reach))
                .collect()
        };
        let (route, shadow) = (near(&self.route), near(&self.shadow));
        let (place, _) = places
            .enumerate()
            .filter(|&(_, place)| self.is_free(place))
            .map(|(order, place)| {
                let cost = self.cost(place, point, &route, &shadow);
                (place, order as f32 + cost)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        self.taken.push(place);
        self.leaders.extend(leader(place, point));
        Some(place)
    }

    /// Another place for a label that something is passing over, or the same if there is none.
    pub fn aside(&self, place: Rect, point: Pos2, prefers_right: bool, passing: &[Rect]) -> Rect {
        if !passing.iter().any(|mark| mark.intersects(place)) {
            return place;
        }
        let mut others = self.clone();
        others.taken.retain(|&taken| taken != place);
        others.taken.extend(passing);
        others
            .beside(point, place.size(), prefers_right)
            .unwrap_or(place)
    }

    /// The first of these places that is free and hides the least of the route, or else the first.
    pub fn clearest(&self, places: [Rect; 4]) -> Rect {
        let hidden = |place: &Rect| -> f32 {
            let lines = self.route.iter();
            lines.map(|&line| length_inside(line, *place)).sum()
        };
        let free = places.into_iter().filter(|&place| self.is_free(place));
        free.min_by(|a, b| hidden(a).total_cmp(&hidden(b)))
            .unwrap_or(places[0])
    }

    /// Points of route and shadow in the way, and a price for lines through text.
    fn cost(&self, place: Rect, point: Pos2, route: &[Segment], shadow: &[Segment]) -> f32 {
        const CROSSING: f32 = 80.0;
        const AIRCRAFT: f32 = 10.0;
        const GROUND_MARK: f32 = 4.0;
        let inside = |lines: &[Segment], rect: Rect| -> f32 {
            lines.iter().map(|&line| length_inside(line, rect)).sum()
        };
        let hidden = inside(route, place)
            + 0.5 * inside(route, place.expand(AIRCRAFT))
            + 0.5 * inside(shadow, place.expand(GROUND_MARK));
        let is_crossed = |line: Segment, rect: Rect| length_inside(line, rect) > 0.0;
        let through_text = leader(place, point).map_or(0, |line| {
            let others = self.taken.iter().filter(|taken| !taken.contains(point));
            others.filter(|&&taken| is_crossed(line, taken)).count()
        });
        let under_lines = self.leaders.iter().filter(|&&line| is_crossed(line, place));
        hidden + CROSSING * (through_text + under_lines.count()) as f32
    }

    fn is_free(&self, rect: Rect) -> bool {
        self.area.contains_rect(rect)
            && self
                .taken
                .iter()
                .all(|taken| !taken.expand(CLEARANCE).intersects(rect))
    }
}

/// The line that joins a label to its point, unless it stands right beside it.
pub fn leader(place: Rect, point: Pos2) -> Option<Segment> {
    let nearest = place.clamp(point);
    (nearest.distance(point) > 16.0)
        .then(|| [point + (nearest - point).normalized() * 8.0, nearest])
}

fn length_inside([from, to]: Segment, rect: Rect) -> f32 {
    let along = to - from;
    let (mut start, mut end) = (0.0_f32, 1.0_f32);
    for (origin, step, range) in [
        (from.x, along.x, rect.x_range()),
        (from.y, along.y, rect.y_range()),
    ] {
        if step == 0.0 {
            if !range.contains(origin) {
                return 0.0;
            }
            continue;
        }
        let (a, b) = ((range.min - origin) / step, (range.max - origin) / step);
        start = start.max(a.min(b));
        end = end.min(a.max(b));
    }
    (end - start).max(0.0) * along.length()
}

fn direction_sign(direction: Vec2) -> Vec2 {
    let sign = |value: f32| if value == 0.0 { 0.0 } else { value.signum() };
    vec2(sign(direction.x), sign(direction.y))
}

#[cfg(test)]
mod tests {
    use eframe::egui::pos2;
    use proptest::prelude::*;

    use super::*;

    proptest! {
        #[test]
        fn labels_never_overlap_or_leave_the_view(
            points in prop::collection::vec((0.0_f32..400.0, 0.0_f32..300.0, 10.0_f32..160.0, any::<bool>()), 1..40),
        ) {
            let area = Rect::from_min_max(Pos2::ZERO, pos2(400.0, 300.0));
            let mut labels = Labels::new(area);
            let caption = Rect::from_min_size(pos2(12.0, 10.0), vec2(180.0, 16.0));
            labels.avoid(caption);
            let mut placed = vec![caption];
            for (x, y, width, prefers_right) in points {
                let label = labels.beside(pos2(x, y), vec2(width, 16.0), prefers_right);
                if let Some(label) = label {
                    prop_assert!(area.contains_rect(label));
                    prop_assert!(placed.iter().all(|other| !other.intersects(label)));
                    placed.push(label);
                }
            }
        }
    }

    #[test]
    fn a_lone_label_stands_on_its_preferred_side() {
        let area = Rect::from_min_max(Pos2::ZERO, pos2(400.0, 300.0));
        let point = pos2(200.0, 150.0);
        for prefers_right in [true, false] {
            let label = Labels::new(area).beside(point, vec2(60.0, 16.0), prefers_right);
            assert_eq!(label.unwrap().center().x > point.x, prefers_right);
        }
    }

    #[test]
    fn a_label_keeps_off_the_route_if_it_can() {
        let area = Rect::from_min_max(Pos2::ZERO, pos2(400.0, 300.0));
        let point = pos2(200.0, 150.0);
        let mut labels = Labels::new(area);
        let route = [pos2(200.0, 142.0), pos2(400.0, 142.0)];
        labels.spare(vec![route], Vec::new());
        let label = labels.beside(point, vec2(60.0, 16.0), true).unwrap();
        assert_eq!(length_inside(route, label), 0.0);
    }

    #[test]
    fn a_label_leaves_room_for_the_aircraft_on_the_route_and_its_shadow() {
        let area = Rect::from_min_max(Pos2::ZERO, pos2(400.0, 300.0));
        let point = pos2(200.0, 150.0);
        let route = [pos2(200.0, 150.0), pos2(400.0, 150.0)];
        let shadow = [pos2(0.0, 175.0), pos2(400.0, 175.0)];
        let mut labels = Labels::new(area);
        labels.spare(vec![route], vec![shadow]);
        let label = labels.beside(point, vec2(60.0, 16.0), true).unwrap();
        assert_eq!(length_inside(route, label.expand(8.0)), 0.0);
        assert_eq!(length_inside(shadow, label.expand(4.0)), 0.0);
    }

    #[test]
    fn only_a_label_in_the_way_steps_aside() {
        let area = Rect::from_min_max(Pos2::ZERO, pos2(400.0, 300.0));
        let point = pos2(200.0, 150.0);
        let mut labels = Labels::new(area);
        let label = labels.beside(point, vec2(60.0, 16.0), true).unwrap();
        let far = Rect::from_center_size(pos2(50.0, 50.0), Vec2::splat(18.0));
        assert_eq!(labels.aside(label, point, true, &[far]), label);
        let aircraft = Rect::from_center_size(label.center(), Vec2::splat(18.0));
        let aside = labels.aside(label, point, true, &[far, aircraft]);
        assert!(!aside.intersects(aircraft) && area.contains_rect(aside));
        assert_eq!(labels.aside(label, point, true, &[area]), label);
    }

    #[test]
    fn a_leader_goes_around_other_labels() {
        let area = Rect::from_min_max(Pos2::ZERO, pos2(400.0, 300.0));
        let point = pos2(200.0, 150.0);
        let mut labels = Labels::new(area);
        let above = Rect::from_center_size(pos2(200.0, 122.0), vec2(120.0, 10.0));
        labels.avoid(above);
        labels.spare(vec![[pos2(0.0, 150.0), pos2(400.0, 150.0)]], Vec::new());
        let label = labels.beside(point, vec2(80.0, 16.0), true).unwrap();
        let line = leader(label, point);
        assert!(line.is_none_or(|line| length_inside(line, above) == 0.0));
    }

    #[test]
    fn lengths_inside_a_rectangle_are_clipped() {
        let rect = Rect::from_min_max(pos2(10.0, 10.0), pos2(20.0, 20.0));
        for (line, expected) in [
            ([pos2(0.0, 15.0), pos2(40.0, 15.0)], 10.0),
            ([pos2(12.0, 0.0), pos2(12.0, 15.0)], 5.0),
            ([pos2(12.0, 12.0), pos2(15.0, 16.0)], 5.0),
            ([pos2(0.0, 0.0), pos2(40.0, 5.0)], 0.0),
            ([pos2(15.0, 15.0), pos2(15.0, 15.0)], 0.0),
        ] {
            assert!(
                (length_inside(line, rect) - expected).abs() < 1e-3,
                "{line:?}"
            );
        }
    }

    #[test]
    fn a_label_in_a_corner_moves_to_the_free_side() {
        let area = Rect::from_min_max(Pos2::ZERO, pos2(400.0, 300.0));
        let corner = pos2(390.0, 10.0);
        let label = Labels::new(area).beside(corner, vec2(80.0, 16.0), true);
        assert!(label.unwrap().right() < corner.x);
        assert_eq!(
            Labels::new(area).beside(pos2(-5.0, 9.0), vec2(9.0, 9.0), true),
            None
        );
    }
}
