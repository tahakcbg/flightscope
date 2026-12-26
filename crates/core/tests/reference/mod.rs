#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub time_ms: i64,
    pub values: [f64; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Expected {
    OutOfRange,
    Observed(Row),
    Between { left: Row, right: Row },
    Gap { left: Row, right: Row },
}

pub fn read(csv: &str) -> Vec<Row> {
    csv.lines()
        .skip(1)
        .map(|line| {
            let mut cells = line.split(',');
            let time_ms = cells.next().unwrap().parse().unwrap();
            let values = std::array::from_fn(|_| cells.next().unwrap().parse().unwrap());
            Row { time_ms, values }
        })
        .collect()
}

pub fn query(rows: &[Row], time_ms: i64, threshold_ms: u64) -> Expected {
    let mut left: Option<Row> = None;
    let mut right: Option<Row> = None;
    for &row in rows {
        if row.time_ms == time_ms {
            return Expected::Observed(row);
        }
        if row.time_ms < time_ms {
            if left.is_none_or(|best| row.time_ms > best.time_ms) {
                left = Some(row);
            }
        } else if right.is_none_or(|best| row.time_ms < best.time_ms) {
            right = Some(row);
        }
    }
    match (left, right) {
        (Some(left), Some(right)) => {
            let interval = i128::from(right.time_ms) - i128::from(left.time_ms);
            if interval > i128::from(threshold_ms) {
                Expected::Gap { left, right }
            } else {
                Expected::Between { left, right }
            }
        }
        _ => Expected::OutOfRange,
    }
}
