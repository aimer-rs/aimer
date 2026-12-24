//! What a running app costs its machine, and what it runs on.

use std::fmt;
use std::str::FromStr;
use std::time::Duration;

/// A reading of an app's process, and what it says about itself.
///
/// Its text form is what travels: `KEY=VALUE` lines, those of the facts starting
/// with a colon. Numbers the platform does not give are left out.
///
/// # Examples
///
/// ```
/// use aimer_inspect::Vitals;
///
/// let vitals: Vitals = "resident=4096\ncpu-us=1500\n:Renderer=Metal\n".parse().expect("vitals");
/// assert_eq!(vitals.resident, Some(4096));
/// assert_eq!(vitals.heap, None);
/// assert_eq!(vitals.facts, [("Renderer".to_owned(), "Metal".to_owned())]);
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Vitals {
    /// The memory the process has resident, in bytes.
    pub resident: Option<u64>,
    /// The CPU time all its threads have taken since it started.
    pub cpu: Option<Duration>,
    /// What the widget tree has mapped, in bytes.
    pub heap: Option<u64>,
    /// Names and values, in the order to show them. A name holds no `=`.
    pub facts: Vec<(String, String)>,
}

/// Text that is not [`Vitals`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VitalsError;

impl fmt::Display for VitalsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not vitals: expected `KEY=VALUE` lines")
    }
}

impl std::error::Error for VitalsError {}

impl fmt::Display for Vitals {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let numbers = [
            ("resident", self.resident),
            ("cpu-us", self.cpu.map(|cpu| cpu.as_micros() as u64)),
            ("heap", self.heap),
        ];
        for (key, value) in numbers {
            if let Some(value) = value {
                writeln!(f, "{key}={value}")?;
            }
        }
        for (name, value) in &self.facts {
            writeln!(f, ":{name}={}", value.replace(['\n', '\r'], " "))?;
        }
        Ok(())
    }
}

impl FromStr for Vitals {
    type Err = VitalsError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut vitals = Self::default();
        for line in text.lines() {
            let (key, value) = line.split_once('=').ok_or(VitalsError)?;
            if let Some(name) = key.strip_prefix(':') {
                vitals.facts.push((name.to_owned(), value.to_owned()));
                continue;
            }
            let number = || value.parse::<u64>().map(Some).map_err(|_| VitalsError);
            match key {
                "resident" => vitals.resident = number()?,
                "cpu-us" => vitals.cpu = number()?.map(Duration::from_micros),
                "heap" => vitals.heap = number()?,
                // A later app may measure more.
                _ => {}
            }
        }
        Ok(vitals)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vitals_read_back_as_they_were_written() {
        let full = Vitals {
            resident: Some(1 << 30),
            cpu: Some(Duration::from_micros(1_234_567)),
            heap: Some(0),
            facts: vec![("Window".into(), "a = b".into()), ("Empty".into(), String::new())],
        };
        for vitals in [Vitals::default(), full] {
            assert_eq!(vitals.to_string().parse(), Ok(vitals));
        }
    }

    #[test]
    fn unknown_numbers_are_skipped_and_broken_ones_are_not() {
        assert_eq!(
            "gpu=high\nheap=3\n".parse::<Vitals>().map(|vitals| vitals.heap),
            Ok(Some(3))
        );
        for text in ["heap", "heap=much", "\n"] {
            assert_eq!(text.parse::<Vitals>(), Err(VitalsError), "{text:?}");
        }
    }
}
