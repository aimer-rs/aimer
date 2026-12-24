//! How long the app's frames took, step by step.

use std::fmt;
use std::str::FromStr;
use std::time::Duration;

/// One frame: its work on the UI thread, then what became of it.
///
/// What follows the UI thread runs beside the next frame's work there, so it is
/// not part of [`Frame::total`]. It is `None` where the renderer cannot tell,
/// and for a frame that never got that far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    /// Counts up by one for every recorded frame.
    pub index: u64,
    /// When it began, since the app first recorded a frame.
    pub start: Duration,
    /// Building the widgets that changed, and laying them out.
    pub rebuild: Duration,
    /// Bringing the render tree up to date with the elements.
    pub sync: Duration,
    /// Walking the elements that paint.
    pub draw: Duration,
    /// Finding what changed on screen and recording its commands.
    pub record: Duration,
    /// How many widgets were built.
    pub builds: u32,
    /// Turning the commands into the GPU's, on the raster thread.
    pub encode: Option<Duration>,
    /// From the GPU starting on the frame to it being done.
    pub gpu: Option<Duration>,
    /// From the frame beginning to it being on the screen.
    pub shown: Option<Duration>,
}

impl Frame {
    /// The whole frame's time on the UI thread.
    pub fn total(&self) -> Duration {
        self.rebuild + self.sync + self.draw + self.record
    }

    /// The longest of the UI thread's, the raster thread's and the GPU's time.
    /// They work on different frames at once, so this is what limits how often
    /// a frame can be shown.
    pub fn longest(&self) -> Duration {
        let after = self.encode.unwrap_or_default().max(self.gpu.unwrap_or_default());
        self.total().max(after)
    }
}

/// Recorded frames, oldest first. Its text form is what travels: a line for
/// each frame, times in microseconds, `-` for one that is not known.
///
/// # Examples
///
/// ```
/// use aimer_inspect::Frames;
///
/// let frames: Frames = "7 1000 200 30 40 50 3 90 700 -\n".parse().expect("one frame");
/// assert_eq!(frames.frames[0].total().as_micros(), 320);
/// assert_eq!(frames.frames[0].longest().as_micros(), 700);
/// assert_eq!(frames.to_string(), "7 1000 200 30 40 50 3 90 700 -\n");
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frames {
    /// The frames, oldest first.
    pub frames: Vec<Frame>,
}

/// Text that is not [`Frames`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FramesError;

impl fmt::Display for FramesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not frames: expected `INDEX START REBUILD SYNC DRAW RECORD BUILDS` on each line")
    }
}

impl std::error::Error for FramesError {}

impl fmt::Display for Frames {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for frame in &self.frames {
            let Frame {
                index,
                start,
                rebuild,
                sync,
                draw,
                record,
                builds,
                encode,
                gpu,
                shown,
            } = *frame;
            write!(
                f,
                "{index} {} {} {} {} {} {builds}",
                start.as_micros(),
                rebuild.as_micros(),
                sync.as_micros(),
                draw.as_micros(),
                record.as_micros(),
            )?;
            for time in [encode, gpu, shown] {
                match time {
                    Some(time) => write!(f, " {}", time.as_micros())?,
                    None => f.write_str(" -")?,
                }
            }
            f.write_str("\n")?;
        }
        Ok(())
    }
}

impl FromStr for Frames {
    type Err = FramesError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let frames = text
            .lines()
            .map(|line| parse_frame(line).ok_or(FramesError))
            .collect::<Result<_, _>>()?;
        Ok(Self { frames })
    }
}

fn parse_frame(line: &str) -> Option<Frame> {
    let mut words = line.split_ascii_whitespace();
    let mut number = || words.next()?.parse::<u64>().ok();
    let mut frame = Frame {
        index: number()?,
        start: Duration::from_micros(number()?),
        rebuild: Duration::from_micros(number()?),
        sync: Duration::from_micros(number()?),
        draw: Duration::from_micros(number()?),
        record: Duration::from_micros(number()?),
        builds: number()?.try_into().ok()?,
        ..Frame::default()
    };
    // An app from before these were told says nothing here.
    let mut told = || number().map(Duration::from_micros);
    frame.encode = told();
    frame.gpu = told();
    frame.shown = told();
    Some(frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(index: u64) -> Frame {
        let micros = Duration::from_micros;
        Frame {
            index,
            start: micros(index * 8_333),
            rebuild: micros(400),
            sync: micros(30),
            draw: micros(20),
            record: micros(10),
            builds: 5,
            encode: Some(micros(300)),
            gpu: None,
            shown: Some(micros(9_000)),
        }
    }

    #[test]
    fn frames_read_back_as_they_were_written() {
        for frames in [
            Frames::default(),
            Frames {
                frames: vec![frame(1), frame(2)],
            },
        ] {
            assert_eq!(frames.to_string().parse(), Ok(frames));
        }
    }

    #[test]
    fn a_later_app_may_say_more_about_a_frame_but_not_less() {
        let frames: Frames = "1 2 3 4 5 6 7 8 9 10 something-new\n"
            .parse()
            .expect("extra words are ignored");
        assert_eq!(
            (frames.frames[0].builds, frames.frames[0].shown),
            (7, Some(Duration::from_micros(10)))
        );
        let frames: Frames = "1 2 3 4 5 6 7\n"
            .parse()
            .expect("an app from before the GPU was told of");
        assert_eq!(
            (frames.frames[0].encode, frames.frames[0].gpu, frames.frames[0].shown),
            (None, None, None)
        );
        for text in ["1 2 3 4 5 6", "1 2 3 4 5 6 x", "1 2 3 4 5 6 7\n\n1 2 3 4 5 6 7"] {
            assert_eq!(text.parse::<Frames>(), Err(FramesError), "{text:?}");
        }
    }

    #[test]
    fn a_frame_takes_what_its_steps_take() {
        assert_eq!(frame(1).total(), Duration::from_micros(460));
        assert_eq!(frame(1).longest(), Duration::from_micros(460));
        let micros = Duration::from_micros;
        assert_eq!(
            Frame {
                gpu: Some(micros(900)),
                ..frame(1)
            }
            .longest(),
            micros(900)
        );
        assert_eq!(
            Frame {
                encode: Some(micros(800)),
                ..frame(1)
            }
            .longest(),
            micros(800)
        );
    }
}
