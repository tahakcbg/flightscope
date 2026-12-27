use crate::record::Record;

const WORD: usize = 64;
const GROUP: usize = 8;
const MAX_DIGITS: usize = 15;
const POWERS: [u64; GROUP + 1] = [
    1,
    10,
    100,
    1_000,
    10_000,
    100_000,
    1_000_000,
    10_000_000,
    100_000_000,
];

const DIVISORS: [f64; GROUP + 1] = [1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8];

/// The positions of every comma, point and newline in a block. Knowing them in advance lets
/// plain numbers be converted side by side, without a branch for each digit.
#[derive(Default)]
pub(crate) struct Marks {
    positions: Vec<u32>,
    next: usize,
}

impl Marks {
    pub(crate) fn index(&mut self, block: &[u8]) {
        self.next = 0;
        self.positions.clear();
        self.positions.reserve(block.len() / 4);
        for (ordinal, bytes) in block.chunks(WORD).enumerate() {
            let mut bits = match bytes.first_chunk::<WORD>() {
                Some(bytes) => mark_bits(bytes),
                None => {
                    let mut padded = [0; WORD];
                    padded[..bytes.len()].copy_from_slice(bytes);
                    mark_bits(&padded)
                }
            };
            let base = (ordinal * WORD) as u32;
            let count = bits.count_ones() as usize;
            let mut found = [0; WORD];
            for group in found.chunks_mut(GROUP).take(count.div_ceil(GROUP)) {
                for position in group {
                    *position = base.wrapping_add(bits.trailing_zeros());
                    bits &= bits.wrapping_sub(1);
                }
            }
            self.positions.extend_from_slice(&found[..count]);
        }
    }

    pub(crate) fn skip_to(&mut self, start: usize) {
        let passed = self.positions[self.next..]
            .iter()
            .take_while(|&&position| (position as usize) < start)
            .count();
        self.next += passed;
    }

    /// Reads a record of unquoted, unpadded decimals of ordinary length and returns where the
    /// next one starts. Anything else is left to the general parser, which also explains errors.
    #[inline(always)]
    pub(crate) fn plain_record(&mut self, block: &[u8], start: usize) -> Option<(Record, usize)> {
        let marks = self.positions.get(self.next..)?;
        let mut fields = Fields {
            block,
            marks,
            used: 0,
            at: start,
            is_plain: true,
        };
        let time = fields.next::<true>(b',')?;
        let values = [
            fields.next::<false>(b',')?.value(),
            fields.next::<false>(b',')?.value(),
            fields.next::<false>(b',')?.value(),
            fields.next::<false>(b'\n')?.value(),
        ];
        let Fields {
            used,
            at,
            mut is_plain,
            ..
        } = fields;
        is_plain &= time.decimals == 0 && block[start + time.length] == b',';
        if !is_plain {
            return None;
        }
        self.next += used;
        let time_ms = time.digits as i64;
        let time_ms = if time.is_negative { -time_ms } else { time_ms };
        Some(((time_ms, values), at))
    }
}

struct Fields<'a> {
    block: &'a [u8],
    marks: &'a [u32],
    used: usize,
    at: usize,
    is_plain: bool,
}

impl Fields<'_> {
    #[inline(always)]
    fn next<const WIDE: bool>(&mut self, last: u8) -> Option<Number> {
        let block = self.block;
        let first = *self.marks.get(self.used)? as usize;
        let has_point = *block.get(first)? == b'.';
        self.used += 1 + usize::from(has_point);
        let end = *self.marks.get(self.used - 1)? as usize;
        self.is_plain &= *block.get(end)? == last;
        let is_crlf = last == b'\n' && end > 0 && block[end - 1] == b'\r';
        let digits_end = end - usize::from(is_crlf);
        let point = if has_point { first } else { digits_end };
        let number = Number::read::<WIDE>(block, self.at, point, digits_end)?;
        self.is_plain &= number.is_plain;
        self.at = end + 1;
        Some(number)
    }
}

struct Number {
    digits: u64,
    decimals: usize,
    length: usize,
    is_negative: bool,
    is_plain: bool,
}

impl Number {
    #[inline(always)]
    fn read<const WIDE: bool>(
        block: &[u8],
        start: usize,
        point: usize,
        end: usize,
    ) -> Option<Self> {
        let is_negative = *block.get(start)? == b'-';
        let whole = point.wrapping_sub(start + usize::from(is_negative));
        let decimals = (end - point).saturating_sub(1);
        let high = if WIDE && whole > GROUP {
            Group::before(block, point - GROUP, whole - GROUP)?
        } else {
            Group::EMPTY
        };
        let low = Group::before(block, point, whole.min(GROUP))?;
        let part = Group::before(block, end, decimals.min(GROUP))?;
        let digits = high.value * POWERS[GROUP] + low.value;
        Some(Self {
            digits: digits
                .wrapping_mul(POWERS[decimals.min(GROUP)])
                .wrapping_add(part.value),
            decimals,
            length: end - start,
            is_negative,
            is_plain: high.is_numeric
                && low.is_numeric
                && part.is_numeric
                && whole.wrapping_sub(1) < if WIDE { MAX_DIGITS } else { GROUP }
                && decimals <= GROUP
                && whole + decimals <= MAX_DIGITS,
        })
    }

    /// Both operands are exact, so the quotient is the correctly rounded decimal value.
    #[inline(always)]
    fn value(&self) -> f64 {
        let magnitude = self.digits as f64 / DIVISORS[self.decimals.min(GROUP)];
        f64::from_bits(magnitude.to_bits() | u64::from(self.is_negative) << 63)
    }
}

struct Group {
    value: u64,
    is_numeric: bool,
}

impl Group {
    const EMPTY: Self = Self {
        value: 0,
        is_numeric: true,
    };

    /// Converts the last `count` of the eight characters before `end`.
    #[inline(always)]
    fn before(block: &[u8], end: usize, count: usize) -> Option<Self> {
        let text = block.get(..end)?.last_chunk::<GROUP>()?;
        let unused = (GROUP.saturating_sub(count) * 8) as u32;
        let digits = (u64::from_le_bytes(*text) ^ 0x3030_3030_3030_3030)
            .unbounded_shr(unused)
            .unbounded_shl(unused);
        let excess = digits.wrapping_add(0x7676_7676_7676_7676) | digits;
        let pairs = digits.wrapping_mul(2561) >> 8 & 0x00ff_00ff_00ff_00ff;
        let fours = pairs.wrapping_mul(6_553_601) >> 16 & 0x0000_ffff_0000_ffff;
        Some(Self {
            value: fours.wrapping_mul(42_949_672_960_001) >> 32,
            is_numeric: excess & 0x8080_8080_8080_8080 == 0,
        })
    }
}

#[inline(always)]
fn mark_bits(bytes: &[u8; WORD]) -> u64 {
    let mut flags = [0_u8; WORD];
    for (slot, (flag, &byte)) in flags.iter_mut().zip(bytes).enumerate() {
        let is_mark = (byte & 0xfd == b',') | (byte == b'\n');
        *flag = u8::from(is_mark) << (slot % GROUP);
    }
    let mut packed = [0; GROUP];
    for (byte, group) in packed.iter_mut().zip(flags.as_chunks::<GROUP>().0) {
        *byte = group.iter().fold(0, |bits, flag| bits | flag);
    }
    u64::from_le_bytes(packed)
}
