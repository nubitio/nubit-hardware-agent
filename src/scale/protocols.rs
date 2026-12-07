use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ProtocolInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub default_baud_rate: u32,
}

pub const SUPPORTED_PROTOCOLS: &[ProtocolInfo] = &[
    ProtocolInfo {
        id: "excell",
        name: "Excell",
        description: "Balanzas Excell (stream continuo ASCII, común en retail peruano)",
        default_baud_rate: 9600,
    },
    ProtocolInfo {
        id: "generic",
        name: "Genérico continuo",
        description: "Extrae el primer número decimal de cada línea con unidad opcional",
        default_baud_rate: 9600,
    },
    ProtocolInfo {
        id: "cas",
        name: "CAS",
        description: "CAS CI/LP/ER (WGT:, WT, stream con kg/g)",
        default_baud_rate: 9600,
    },
    ProtocolInfo {
        id: "toledo",
        name: "Toledo / Mettler (continuo)",
        description: "Mettler Toledo Prix, PS, Tiger (línea con peso y unidad)",
        default_baud_rate: 9600,
    },
    ProtocolInfo {
        id: "toledo_stx",
        name: "Toledo STX/ETX",
        description: "Tramas enmarcadas STX…ETX con peso en ASCII",
        default_baud_rate: 9600,
    },
    ProtocolInfo {
        id: "mettler_sics",
        name: "Mettler MT-SICS",
        description: "Respuestas SICS (S S, SI) con peso y unidad SI",
        default_baud_rate: 9600,
    },
    ProtocolInfo {
        id: "dibal",
        name: "Dibal",
        description: "Dibal G/M/L series (retail, formato peso fijo)",
        default_baud_rate: 9600,
    },
    ProtocolInfo {
        id: "kretz",
        name: "Kretz",
        description: "Kretz ARS/eKO (muy usada en LATAM, stream numérico)",
        default_baud_rate: 9600,
    },
    ProtocolInfo {
        id: "magellan",
        name: "Magellan / Datalogic",
        description: "Scanner-balanza retail, líneas con peso embebido",
        default_baud_rate: 9600,
    },
    ProtocolInfo {
        id: "avery",
        name: "Avery Berkel",
        description: "Avery Berkel FX/XI (stream continuo con separadores)",
        default_baud_rate: 9600,
    },
    ProtocolInfo {
        id: "rahul",
        name: "Rahul / genérica china",
        description: "Formato +00000.000kg o similar (variante budget)",
        default_baud_rate: 9600,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleProtocol {
    Excell,
    Generic,
    Cas,
    Toledo,
    ToledoStx,
    MettlerSics,
    Dibal,
    Kretz,
    Magellan,
    Avery,
    Rahul,
}

impl ScaleProtocol {
    pub fn parse_id(id: &str) -> Option<Self> {
        match id.trim().to_ascii_lowercase().as_str() {
            "excell" => Some(Self::Excell),
            "generic" | "generico" | "genérico" => Some(Self::Generic),
            "cas" => Some(Self::Cas),
            "toledo" | "mettler" | "toledo_continuous" => Some(Self::Toledo),
            "toledo_stx" | "toledo-stx" | "stx" => Some(Self::ToledoStx),
            "mettler_sics" | "mt-sics" | "sics" => Some(Self::MettlerSics),
            "dibal" => Some(Self::Dibal),
            "kretz" => Some(Self::Kretz),
            "magellan" | "datalogic" => Some(Self::Magellan),
            "avery" | "avery_berkel" | "berkel" => Some(Self::Avery),
            "rahul" | "china" | "fixed" => Some(Self::Rahul),
            _ => None,
        }
    }

    pub fn info(self) -> &'static ProtocolInfo {
        SUPPORTED_PROTOCOLS
            .iter()
            .find(|p| Self::parse_id(p.id) == Some(self))
            .expect("protocol metadata missing")
    }

    pub fn parse_line(self, raw: &str) -> Option<ParsedWeight> {
        let line = sanitize_line(raw);

        match self {
            Self::Excell => parse_excell(&line).or_else(|| parse_generic(&line)),
            Self::Generic => parse_generic(&line),
            Self::Cas => parse_cas(&line).or_else(|| parse_generic(&line)),
            Self::Toledo => parse_toledo(&line).or_else(|| parse_generic(&line)),
            Self::ToledoStx => parse_toledo_stx(raw).or_else(|| parse_toledo(&line)),
            Self::MettlerSics => parse_mettler_sics(&line).or_else(|| parse_generic(&line)),
            Self::Dibal => parse_dibal(&line).or_else(|| parse_generic(&line)),
            Self::Kretz => parse_kretz(&line).or_else(|| parse_generic(&line)),
            Self::Magellan => parse_magellan(&line).or_else(|| parse_generic(&line)),
            Self::Avery => parse_avery(&line).or_else(|| parse_generic(&line)),
            Self::Rahul => parse_rahul(&line).or_else(|| parse_generic(&line)),
        }
    }
}

/// What the scale itself says about a frame, in the "ST,GS,+0.435kg" family of formats
/// (A&D, CAS, Excell and their clones): the first field is ST, US or OL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameFlag {
    /// No flag, or one this agent does not know.
    None,
    Stable,
    /// The weight is still moving.
    Unstable,
    /// Over capacity: the number in the frame, if any, is not a weight.
    Overload,
}

pub fn frame_flag(raw: &str) -> FrameFlag {
    let line = sanitize_line(raw);
    let Some((first, _)) = line.split_once(',') else {
        return FrameFlag::None;
    };
    match first.trim().to_ascii_uppercase().as_str() {
        "ST" => FrameFlag::Stable,
        "US" => FrameFlag::Unstable,
        "OL" => FrameFlag::Overload,
        _ => FrameFlag::None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedWeight {
    pub value: f64,
    pub unit: WeightUnit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WeightUnit {
    Kg,
    G,
    Lb,
    Oz,
    Unknown,
}

impl WeightUnit {
    pub fn as_kg(self, value: f64) -> f64 {
        match self {
            WeightUnit::Kg | WeightUnit::Unknown => value,
            WeightUnit::G => value / 1000.0,
            WeightUnit::Lb => value * 0.453_592_37,
            WeightUnit::Oz => value * 0.028_349_523_125,
        }
    }
}

fn sanitize_line(raw: &str) -> String {
    raw.chars()
        .filter(|c| *c != '\x02' && *c != '\x03' && *c != '\x1b')
        .collect::<String>()
        .trim()
        .to_string()
}

fn parse_generic(line: &str) -> Option<ParsedWeight> {
    let numbers = scan_numbers(line);
    // A line can carry other numbers (status, address, tare). The weight is the one with
    // a unit after it, else the first with decimals, else the first.
    let chosen = numbers
        .iter()
        .find(|n| n.unit != WeightUnit::Unknown)
        .or_else(|| numbers.iter().find(|n| n.has_fraction))
        .or_else(|| numbers.first())?;
    Some(ParsedWeight {
        value: chosen.value,
        unit: chosen.unit,
    })
}

/// Excell scales stream a continuous ASCII weight line, often fixed-width.
fn parse_excell(line: &str) -> Option<ParsedWeight> {
    if let Some(parsed) = parse_rahul(line) {
        return Some(parsed);
    }

    // W=0.525, WT:0.525, WEIGHT 0.525
    if let Some(rest) = line.split_once(['=', ':']).map(|(_, rhs)| rhs.trim()) {
        if let Some(parsed) = parse_generic(rest) {
            return Some(parsed);
        }
    }

    parse_generic(line)
}

fn parse_cas(line: &str) -> Option<ParsedWeight> {
    let upper = line.to_ascii_uppercase();
    if let Some(rest) = upper
        .strip_prefix("WGT:")
        .or_else(|| upper.strip_prefix("WT"))
    {
        return parse_generic(rest.trim());
    }
    parse_generic(line)
}

fn parse_toledo(line: &str) -> Option<ParsedWeight> {
    // Lines like "S S     0.525 kg" or "   0.525 kg"
    parse_generic(line)
}

fn parse_toledo_stx(raw: &str) -> Option<ParsedWeight> {
    let start = raw.find('\x02')?;
    let end = raw[start..].find('\x03')?;
    let frame = &raw[start + 1..start + end];
    parse_toledo(frame)
}

fn parse_mettler_sics(line: &str) -> Option<ParsedWeight> {
    // "S S     0.525 kg" or "SI     0.525 kg"
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() >= 3 && (parts[0] == "S" || parts[0] == "SI") {
        return parse_generic(&parts[2..].join(" "));
    }
    parse_generic(line)
}

fn parse_dibal(line: &str) -> Option<ParsedWeight> {
    // Often: <STX>PPPPPP.UUUkg<ETX> or plain decimal with kg
    parse_generic(line)
}

fn parse_kretz(line: &str) -> Option<ParsedWeight> {
    // Kretz streams a numeric field, sometimes prefixed with status chars.
    let digits = line
        .chars()
        .skip_while(|c| !c.is_ascii_digit() && *c != '+' && *c != '-')
        .collect::<String>();
    parse_generic(&digits)
}

fn parse_magellan(line: &str) -> Option<ParsedWeight> {
    // Embedded weight fields in longer retail lines.
    if let Some(parsed) = parse_generic(line) {
        return Some(parsed);
    }
    None
}

fn parse_avery(line: &str) -> Option<ParsedWeight> {
    // Avery often uses comma decimal in LATAM configs.
    let normalized = line.replace(',', ".");
    parse_generic(&normalized)
}

fn parse_rahul(line: &str) -> Option<ParsedWeight> {
    // +00000.525kg / -0001.250kg fixed width
    if line.trim().len() < 5 {
        return None;
    }
    parse_generic(line)
}

struct NumberToken {
    value: f64,
    has_fraction: bool,
    /// The unit written right after the number, if any.
    unit: WeightUnit,
}

/// Every number in the line, in order. Accepts a comma as the decimal separator and a
/// sign separated from the digits by spaces ("+  0.435").
fn scan_numbers(input: &str) -> Vec<NumberToken> {
    fn finish(token: &mut String, rest: &str, out: &mut Vec<NumberToken>) {
        let text = token.trim_end_matches('.');
        if text.bytes().any(|b| b.is_ascii_digit()) {
            if let Ok(value) = text.parse::<f64>() {
                out.push(NumberToken {
                    value,
                    has_fraction: text.contains('.'),
                    unit: unit_at_start(rest),
                });
            }
        }
        token.clear();
    }

    let mut out = Vec::new();
    let mut token = String::new();
    let mut has_digit = false;
    // Where the text after the last digit of the current token starts.
    let mut after_digits = 0;

    for (idx, ch) in input.char_indices() {
        if ch.is_ascii_digit() {
            token.push(ch);
            has_digit = true;
            after_digits = idx + 1;
        } else if (ch == '.' || ch == ',') && has_digit {
            token.push('.');
        } else if ch.is_ascii_whitespace() && (token == "+" || token == "-") {
            continue;
        } else {
            finish(&mut token, &input[after_digits..], &mut out);
            has_digit = false;
            if ch == '+' || ch == '-' {
                token.push(ch);
            }
        }
    }
    finish(&mut token, &input[after_digits..], &mut out);
    out
}

/// The unit a number is followed by: "kg" in "0.435kg" or "0.435 kg". Letters elsewhere
/// in the line (the G of "ST,GS" or of "WEIGHT") are not a unit.
fn unit_at_start(rest: &str) -> WeightUnit {
    let word: String = rest
        .trim_start()
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect();
    match word.to_ascii_lowercase().as_str() {
        "kg" | "kgs" => WeightUnit::Kg,
        "g" | "gr" => WeightUnit::G,
        "lb" | "lbs" => WeightUnit::Lb,
        "oz" => WeightUnit::Oz,
        _ => WeightUnit::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excell_stream_line() {
        let parsed = ScaleProtocol::Excell.parse_line("     0.525 kg").unwrap();
        assert!((parsed.value - 0.525).abs() < f64::EPSILON);
        assert_eq!(parsed.unit, WeightUnit::Kg);
    }

    #[test]
    fn cas_wgt_prefix() {
        let parsed = ScaleProtocol::Cas.parse_line("WGT:1.250").unwrap();
        assert!((parsed.value - 1.250).abs() < f64::EPSILON);
    }

    #[test]
    fn rahul_fixed_width() {
        let parsed = ScaleProtocol::Rahul.parse_line("+00001.250kg").unwrap();
        assert!((parsed.value - 1.250).abs() < f64::EPSILON);
    }

    #[test]
    fn mettler_sics_response() {
        let parsed = ScaleProtocol::MettlerSics
            .parse_line("S S     0.125 kg")
            .unwrap();
        assert!((parsed.value - 0.125).abs() < f64::EPSILON);
    }

    #[test]
    fn generic_status_line_with_spaced_sign() {
        let parsed = ScaleProtocol::Generic
            .parse_line("ST,GS,+  0.435kg")
            .unwrap();
        assert!((parsed.value - 0.435).abs() < f64::EPSILON);
        assert_eq!(parsed.unit, WeightUnit::Kg);
    }

    fn kg(protocol: ScaleProtocol, line: &str) -> f64 {
        let parsed = protocol.parse_line(line).unwrap();
        parsed.unit.as_kg(parsed.value)
    }

    #[test]
    fn letters_outside_the_unit_are_not_grams() {
        // The G of WEIGHT, WGT and GS used to turn these into grams.
        assert!((kg(ScaleProtocol::Excell, "WEIGHT 0.525") - 0.525).abs() < 1e-9);
        assert!((kg(ScaleProtocol::Excell, "WGT:1.250") - 1.250).abs() < 1e-9);
        assert!((kg(ScaleProtocol::Generic, "ST,GS,+0.435") - 0.435).abs() < 1e-9);
        assert!((kg(ScaleProtocol::Generic, "GROSS 1.250") - 1.250).abs() < 1e-9);
    }

    #[test]
    fn units_after_the_number_are_converted() {
        assert!((kg(ScaleProtocol::Toledo, "   500 g") - 0.5).abs() < 1e-9);
        assert!((kg(ScaleProtocol::Generic, "1250g") - 1.25).abs() < 1e-9);
        assert!((kg(ScaleProtocol::Generic, "2 lb") - 0.907_184_74).abs() < 1e-9);
        assert!((kg(ScaleProtocol::Generic, "16 oz") - 0.453_592_37).abs() < 1e-9);
        assert!((kg(ScaleProtocol::Avery, "0,435 kg") - 0.435).abs() < 1e-9);
    }

    #[test]
    fn the_weight_is_not_a_status_or_address_number() {
        assert!((kg(ScaleProtocol::Generic, "ST,GS,00,+0.435") - 0.435).abs() < 1e-9);
        assert!((kg(ScaleProtocol::Generic, "01 ST 1250 g") - 1.25).abs() < 1e-9);
        assert!((kg(ScaleProtocol::Generic, "-  0.020kg") + 0.020).abs() < 1e-9);
    }

    #[test]
    fn reads_the_scale_own_status_field() {
        assert_eq!(frame_flag("ST,GS,+  0.435kg"), FrameFlag::Stable);
        assert_eq!(frame_flag("US,GS,+  0.435kg\r"), FrameFlag::Unstable);
        assert_eq!(frame_flag("\x02ol,GS,+  0.000kg"), FrameFlag::Overload);
        assert_eq!(frame_flag("     0.525 kg"), FrameFlag::None);
        assert_eq!(frame_flag("USB 0.5"), FrameFlag::None);
    }

    #[test]
    fn lines_without_a_number_give_no_reading() {
        for line in ["OL", "-------", "ST,GS,+ kg", "1,250.5 kg"] {
            assert!(ScaleProtocol::Generic.parse_line(line).is_none(), "{line}");
        }
    }
}
