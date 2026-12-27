use eframe::egui::{Pos2, Rect, Vec2, vec2};

const CLEARANCE: f32 = 3.0;

/// Finds places for labels, most important first, so that none covers another or leaves the view.
#[derive(Debug)]
pub struct Labels {
    area: Rect,
    taken: Vec<Rect>,
    line: Vec<Pos2>,
}

impl Labels {
    pub fn new(area: Rect) -> Self {
        Self {
            area: area.shrink(CLEARANCE),
            taken: Vec::new(),
            line: Vec::new(),
        }
    }

    /// Prefers places that hide none of these points of the drawn route.
    pub fn spare(&mut self, line: Vec<Pos2>) {
        self.line = line;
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

    /// Puts a label beside a point, on the preferred side if there is room.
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
        let places = [12.0, 24.0, 40.0].into_iter().flat_map(|distance| {
            directions.map(|direction| {
                let half = size * 0.5;
                let center = point + direction * distance + half * direction_sign(direction);
                Rect::from_center_size(center, size)
            })
        });
        let place = places
            .filter(|&place| self.is_free(place))
            .min_by_key(|&place| self.hidden_by(place))?;
        self.taken.push(place);
        Some(place)
    }

    fn hidden_by(&self, rect: Rect) -> usize {
        self.line
            .iter()
            .filter(|&&point| rect.contains(point))
            .count()
    }

    fn is_free(&self, rect: Rect) -> bool {
        self.area.contains_rect(rect)
            && self
                .taken
                .iter()
                .all(|taken| !taken.expand(CLEARANCE).intersects(rect))
    }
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
        let line: Vec<Pos2> = (0..200).map(|x| pos2(200.0 + x as f32, 142.0)).collect();
        labels.spare(line.clone());
        let label = labels.beside(point, vec2(60.0, 16.0), true).unwrap();
        assert!(!line.into_iter().any(|point| label.contains(point)));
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
