//! What an inspector polls an app for, to know when to read the tree again.

use std::fmt;
use std::str::FromStr;

/// How things stand in an inspected app.
///
/// Its text form, four numbers, is what travels.
///
/// # Examples
///
/// ```
/// use aimer_inspect::Status;
///
/// let status: Status = "7 1 42 0".parse().expect("four numbers");
/// assert_eq!((status.revision, status.picked), (7, Some(42)));
/// assert_eq!(status.to_string(), "7 1 42 0");
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// Moves when the widgets were built or laid out again: a tree read at
    /// another revision is out of date.
    pub revision: u64,
    /// How many elements have been picked in the app, ever.
    pub picks: u64,
    /// The element picked last.
    pub picked: Option<u64>,
    /// Whether the app's presses pick elements instead of acting on it.
    pub picking: bool,
}

/// A line that is not a [`Status`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusError;

impl fmt::Display for StatusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a status: expected `REVISION PICKS PICKED PICKING`")
    }
}

impl std::error::Error for StatusError {}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            revision,
            picks,
            picked,
            picking,
        } = *self;
        write!(f, "{revision} {picks} {} {}", picked.unwrap_or(0), u8::from(picking))
    }
}

impl FromStr for Status {
    type Err = StatusError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut words = text.split_ascii_whitespace();
        let mut number = || {
            words
                .next()
                .and_then(|word| word.parse::<u64>().ok())
                .ok_or(StatusError)
        };
        let revision = number()?;
        let picks = number()?;
        // No element has the identity 0, so it stands for none.
        let picked = Some(number()?).filter(|&id| id != 0);
        let picking = match number()? {
            0 => false,
            1 => true,
            _ => return Err(StatusError),
        };
        Ok(Self {
            revision,
            picks,
            picked,
            picking,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_reads_back_as_it_was_written() {
        for status in [
            Status::default(),
            Status {
                revision: 9,
                picks: 2,
                picked: Some(31),
                picking: true,
            },
        ] {
            assert_eq!(status.to_string().parse(), Ok(status));
        }
    }

    #[test]
    fn a_later_app_may_say_more_but_not_less() {
        let status: Status = "1 0 0 0 something-new".parse().expect("extra words are ignored");
        assert_eq!(status.revision, 1);
        for line in ["", "1 2 3", "1 2 x 0", "1 2 3 yes"] {
            assert_eq!(line.parse::<Status>(), Err(StatusError), "{line}");
        }
    }
}
