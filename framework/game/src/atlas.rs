use std::fmt;
use std::sync::Arc;
use std::task::Poll;

use aimer_effect_pipeline::{SpriteFilter, SpriteSheet, SpriteSheetError};

/// Where a picture is in a sheet, `[x, y, width, height]` in texels: what
/// [`Sprite::new`](aimer_effect_pipeline::Sprite::new) takes.
pub type Region = [f32; 4];

/// Decoded pixels that can be cut up and painted over before they go into an [`AtlasBuilder`].
///
/// They are sRGB with straight alpha. A color is `[red, green, blue, alpha]` from `0.0` to `1.0`.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
}

/// Waits for all of `tasks` side by side, or for the first that fails.
async fn all<T, E>(tasks: impl Iterator<Item = impl Future<Output = Result<T, E>>>) -> Result<Vec<T>, E> {
    let mut tasks: Vec<_> = tasks.map(|task| (Box::pin(task), None)).collect();
    std::future::poll_fn(|context| {
        let mut waits = false;
        for (task, done) in &mut tasks {
            if done.is_none() {
                match task.as_mut().poll(context) {
                    Poll::Ready(result) => *done = Some(result?),
                    Poll::Pending => waits = true,
                }
            }
        }
        if waits { Poll::Pending } else { Poll::Ready(Ok(())) }
    })
    .await?;
    Ok(tasks.into_iter().filter_map(|(_, done)| done).collect())
}

/// Why a [`Picture`] could not be made.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PictureError {
    /// The file could not be read.
    Read(String),
    /// The file is not a PNG, or a broken one.
    Decode(String),
}

impl fmt::Display for PictureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(why) => write!(f, "the picture could not be read: {why}"),
            Self::Decode(why) => write!(f, "the picture could not be decoded: {why}"),
        }
    }
}

impl std::error::Error for PictureError {}

impl Picture {
    /// Decodes a PNG file.
    ///
    /// # Errors
    ///
    /// Returns [`PictureError::Decode`] when `file` is not a valid one.
    pub fn decode(file: &[u8]) -> Result<Self, PictureError> {
        let image = image::load_from_memory_with_format(file, image::ImageFormat::Png)
            .map_err(|error| PictureError::Decode(error.to_string()))?
            .to_rgba8();
        Ok(Self {
            width: image.width() as usize,
            height: image.height() as usize,
            rgba: image.into_raw(),
        })
    }

    /// Reads and decodes a PNG that is bundled with the application, by its key from `[assets]` in
    /// `Aimer.toml`: `Picture::load(Assets::FOX.path())`.
    ///
    /// It blocks until the file is read, so it is for the beginning of a game. The web cannot do that and has
    /// only [`fetch`](Self::fetch).
    ///
    /// # Errors
    ///
    /// Returns an error when the file is missing or not a valid PNG.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load(key: &str) -> Result<Self, PictureError> {
        Self::decode(&aimer_assets::read_asset_bytes(key).map_err(PictureError::Read)?)
    }

    /// Like [`load`](Self::load), on every platform: the web fetches the file without blocking. Elsewhere it is
    /// read in the first poll.
    ///
    /// # Errors
    ///
    /// Returns an error when the file is missing or not a valid PNG.
    pub async fn fetch(key: &str) -> Result<Self, PictureError> {
        #[cfg(not(target_arch = "wasm32"))]
        return Self::load(key);
        #[cfg(target_arch = "wasm32")]
        {
            let url = format!("/{}", key.trim_start_matches('/'));
            let file = aimer_assets::fetch_bytes(&url)
                .await
                .map_err(|why| PictureError::Read(format!("{key}: {why}")))?;
            Self::decode(&file)
        }
    }

    /// Fetches many pictures at once, which on the web takes far less time than one after the other. They come
    /// back in the order of `keys`.
    ///
    /// # Errors
    ///
    /// Returns the first error, and gives up the rest.
    ///
    /// ```no_run
    /// # use aimer_game::{Picture, PictureError};
    /// # async fn load() -> Result<(), PictureError> {
    /// let pictures = Picture::fetch_all(["assets/fox.png", "assets/trees.png"]).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn fetch_all<'k>(keys: impl IntoIterator<Item = &'k str>) -> Result<Vec<Self>, PictureError> {
        all(keys.into_iter().map(Self::fetch)).await
    }

    /// Paints a picture pixel by pixel, in rows from the top.
    pub fn from_fn(width: usize, height: usize, mut pixel: impl FnMut(usize, usize) -> [f32; 4]) -> Self {
        let mut rgba = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            for x in 0..width {
                rgba.extend(pixel(x, y).map(|channel| (channel.clamp(0.0, 1.0) * 255.0 + 0.5) as u8));
            }
        }
        Self { width, height, rgba }
    }

    /// Width in pixels.
    #[inline]
    pub fn width(&self) -> usize {
        self.width
    }

    /// Height in pixels.
    #[inline]
    pub fn height(&self) -> usize {
        self.height
    }

    /// The pixels, four bytes each, in rows from the top.
    #[inline]
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    /// The color of a pixel.
    ///
    /// # Panics
    ///
    /// Panics when the pixel is outside of the picture.
    #[inline]
    pub fn at(&self, x: usize, y: usize) -> [f32; 4] {
        assert!(x < self.width && y < self.height, "the pixel is outside of the picture");
        let start = (y * self.width + x) * 4;
        std::array::from_fn(|channel| f32::from(self.rgba[start + channel]) / 255.0)
    }

    /// The alpha at a place that may be outside, where it is clear.
    #[inline]
    pub fn alpha(&self, x: isize, y: isize) -> f32 {
        if x < 0 || y < 0 || x >= self.width as isize || y >= self.height as isize {
            return 0.0;
        }
        f32::from(self.rgba[(y as usize * self.width + x as usize) * 4 + 3]) / 255.0
    }

    /// The smallest `[x, y, width, height]` with everything in it that is not clear, or `None` when all
    /// of it is.
    pub fn bounds(&self) -> Option<[usize; 4]> {
        let (mut left, mut right, mut top, mut bottom) = (usize::MAX, 0, usize::MAX, 0);
        for (index, pixel) in self.rgba.chunks_exact(4).enumerate() {
            if pixel[3] > 0 {
                let (x, y) = (index % self.width, index / self.width);
                (left, right) = (left.min(x), right.max(x));
                (top, bottom) = (top.min(y), bottom.max(y));
            }
        }
        (left <= right).then(|| [left, top, right + 1 - left, bottom + 1 - top])
    }

    /// Cuts a part out.
    ///
    /// # Panics
    ///
    /// Panics when the part is not all inside of the picture.
    pub fn crop(&self, x: usize, y: usize, width: usize, height: usize) -> Self {
        assert!(
            x + width <= self.width && y + height <= self.height,
            "a part of {width}x{height} at {x}, {y} is not inside of a picture of {}x{}",
            self.width,
            self.height
        );
        let mut rgba = Vec::with_capacity(width * height * 4);
        for row in y..y + height {
            let start = (row * self.width + x) * 4;
            rgba.extend_from_slice(&self.rgba[start..start + width * 4]);
        }
        Self { width, height, rgba }
    }

    /// Cuts a strip or a grid of frames apart, row by row. What is left at the right and at the bottom is
    /// no frame.
    ///
    /// # Panics
    ///
    /// Panics when `width` or `height` is zero.
    pub fn cells(&self, width: usize, height: usize) -> Vec<Self> {
        assert!(width > 0 && height > 0, "a frame has a size");
        let columns = self.width / width;
        (0..columns * (self.height / height))
            .map(|index| self.crop(index % columns * width, index / columns * height, width, height))
            .collect()
    }

    /// Changes every pixel: `change` gets its place and its color.
    pub fn map(&self, mut change: impl FnMut(usize, usize, [f32; 4]) -> [f32; 4]) -> Self {
        Self::from_fn(self.width, self.height, |x, y| change(x, y, self.at(x, y)))
    }

    /// Makes the picture `by` times smaller, each pixel the mean of a block. A picture that is drawn at a
    /// part of its size keeps only some of its pixels and looks torn when it is not shrunk before.
    ///
    /// # Panics
    ///
    /// Panics when `by` is zero.
    pub fn shrink(&self, by: usize) -> Self {
        assert!(by > 0, "a block has a size");
        Self::from_fn(self.width / by, self.height / by, |x, y| {
            let (mut sum, mut alpha) = ([0.0; 3], 0.0);
            for index in 0..by * by {
                let pixel = self.at(x * by + index % by, y * by + index / by);
                alpha += pixel[3];
                // What is clear has no color to give.
                for (sum, channel) in sum.iter_mut().zip(pixel) {
                    *sum += channel * pixel[3];
                }
            }
            let [red, green, blue] = sum.map(|channel| channel / alpha.max(0.0001));
            [red, green, blue, alpha / (by * by) as f32]
        })
    }
}

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Picture")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

/// Packs many pictures into one [`SpriteSheet`], so that all of them can be drawn in one batch.
///
/// ```
/// use aimer_effect_pipeline::{Sprite, SpriteBatch, SpriteFilter};
/// use aimer_game::{AtlasBuilder, Picture};
///
/// // A real one comes from `Picture::load(Assets::FOX.path())`.
/// let strip = Picture::from_fn(64, 16, |x, _| [x as f32 / 64.0, 0.5, 0.2, 1.0]);
///
/// let mut atlas = AtlasBuilder::new();
/// let walk = atlas.add_all(&strip.cells(16, 16));
/// let sheet = atlas.build(SpriteFilter::Nearest)?;
///
/// // In `Game::draw`, with `canvas.draw_sprites(&batch)` after it:
/// let mut batch = SpriteBatch::new(&sheet);
/// batch.push(&Sprite::new(walk[2]).position(40.0, 80.0));
/// # Ok::<(), aimer_effect_pipeline::SpriteSheetError>(())
/// ```
#[derive(Clone, Debug)]
pub struct AtlasBuilder {
    width: usize,
    rgba: Vec<u8>,
    x: usize,
    y: usize,
    /// The highest picture of the row.
    row: usize,
}

impl AtlasBuilder {
    /// Begins a sheet that is 2048 texels wide.
    #[inline]
    pub fn new() -> Self {
        Self {
            width: 2048,
            rgba: Vec::new(),
            x: 0,
            y: 0,
            row: 0,
        }
    }

    /// Sets the width of the sheet. Every graphics device takes 4096 texels, and most phones and
    /// computers take 8192.
    ///
    /// # Panics
    ///
    /// Panics when the sheet has a picture already, or when `width` is zero.
    #[inline]
    #[must_use]
    pub fn width(mut self, width: usize) -> Self {
        assert!(self.rgba.is_empty() && width > 0, "the width is set before the first picture");
        self.width = width;
        self
    }

    /// The height so far. It grows with the pictures, and has the same limits as the width.
    #[inline]
    pub fn height(&self) -> usize {
        self.rgba.len() / (self.width * 4)
    }

    /// Adds a picture and tells where it is.
    ///
    /// Pictures lie in rows in the order they are added, a texel apart so that none shows at the edge of
    /// another. Pictures of like height one after the other waste the least.
    ///
    /// # Panics
    ///
    /// Panics when the picture is wider than the sheet.
    pub fn add(&mut self, picture: &Picture) -> Region {
        let (width, height) = (picture.width, picture.height);
        assert!(
            width <= self.width,
            "a picture {width} wide does not fit into a sheet {} wide",
            self.width
        );
        if self.x + width > self.width {
            self.y += self.row + 1;
            (self.x, self.row) = (0, 0);
        }
        self.row = self.row.max(height);
        let stride = self.width * 4;
        let needed = (self.y + self.row) * stride;
        if self.rgba.len() < needed {
            self.rgba.resize(needed, 0);
        }
        if width > 0 {
            for (row, pixels) in picture.rgba.chunks_exact(width * 4).enumerate() {
                let start = (self.y + row) * stride + self.x * 4;
                self.rgba[start..start + pixels.len()].copy_from_slice(pixels);
            }
        }
        let region = [self.x as f32, self.y as f32, width as f32, height as f32];
        self.x += width + 1;
        region
    }

    /// Adds several pictures, such as the [`cells`](Picture::cells) of an animation.
    pub fn add_all(&mut self, pictures: &[Picture]) -> Vec<Region> {
        pictures.iter().map(|picture| self.add(picture)).collect()
    }

    /// Makes the sheet. Keep it for as long as it is drawn.
    ///
    /// # Errors
    ///
    /// Returns [`SpriteSheetError::Empty`] when no picture was added.
    pub fn build(self, filter: SpriteFilter) -> Result<Arc<SpriteSheet>, SpriteSheetError> {
        let height = self.height() as u32;
        SpriteSheet::from_rgba(self.width as u32, height, self.rgba, filter)
    }
}

impl Default for AtlasBuilder {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One color, with a number in red to know it by.
    fn plain(width: usize, height: usize, number: u8) -> Picture {
        Picture::from_fn(width, height, |_, _| [f32::from(number) / 255.0, 0.0, 0.0, 1.0])
    }

    #[test]
    fn pictures_keep_their_pixels_and_never_touch() {
        for seed in 1..=20_u64 {
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut size = || {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                1 + (state % 30) as usize
            };
            let mut atlas = AtlasBuilder::new().width(64);
            let pictures: Vec<_> = (1..=40).map(|number| plain(size(), size(), number)).collect();
            let regions = atlas.add_all(&pictures);
            let sheet = Picture {
                width: 64,
                height: atlas.height(),
                rgba: atlas.rgba.clone(),
            };
            for (index, (picture, region)) in pictures.iter().zip(&regions).enumerate() {
                let [x, y, width, height] = region.map(|value| value as usize);
                assert_eq!(&sheet.crop(x, y, width, height), picture, "seed {seed}, picture {index}");
                // One texel around it is clear.
                let around = |dx: isize, dy: isize| sheet.alpha(x as isize + dx, y as isize + dy);
                let (width, height) = (width as isize, height as isize);
                let clear = (-1..=width).all(|dx| around(dx, -1) + around(dx, height) == 0.0)
                    && (-1..=height).all(|dy| around(-1, dy) + around(width, dy) == 0.0);
                assert!(clear, "seed {seed}, picture {index}");
            }
            let built = atlas.build(SpriteFilter::Nearest).expect("it has pictures");
            assert_eq!((built.width(), built.height() as usize), (64, sheet.height));
        }
    }

    #[test]
    fn a_picture_as_wide_as_the_sheet_fits() {
        let mut atlas = AtlasBuilder::new().width(8);
        assert_eq!(atlas.add(&plain(8, 2, 1)), [0.0, 0.0, 8.0, 2.0]);
        assert_eq!(atlas.add(&plain(8, 2, 2)), [0.0, 3.0, 8.0, 2.0]);
        assert_eq!(atlas.height(), 5);
    }

    #[test]
    #[should_panic(expected = "does not fit into a sheet 8 wide")]
    fn a_picture_wider_than_the_sheet_is_refused() {
        AtlasBuilder::new().width(8).add(&plain(9, 1, 1));
    }

    #[test]
    fn a_sheet_without_pictures_is_an_error() {
        assert_eq!(
            AtlasBuilder::new().build(SpriteFilter::Nearest).err(),
            Some(SpriteSheetError::Empty)
        );
    }

    #[test]
    fn a_strip_is_cut_row_by_row_without_the_rest() {
        let strip = Picture::from_fn(5, 5, |x, y| [(y * 5 + x) as f32 / 255.0, 0.0, 0.0, 1.0]);
        let corners: Vec<u8> = strip.cells(2, 2).iter().map(|cell| cell.rgba()[0]).collect();
        assert_eq!(corners, [0, 2, 10, 12]);
        assert!(strip.cells(6, 1).is_empty());
    }

    #[test]
    #[should_panic(expected = "is not inside of a picture")]
    fn a_part_that_reaches_out_is_refused() {
        plain(4, 4, 1).crop(2, 0, 3, 1);
    }

    #[test]
    fn bounds_leave_out_what_is_clear() {
        let dot = Picture::from_fn(6, 5, |x, y| {
            [1.0, 1.0, 1.0, if (2..4).contains(&x) && y == 3 { 0.1 } else { 0.0 }]
        });
        assert_eq!(dot.bounds(), Some([2, 3, 2, 1]));
        assert_eq!(Picture::from_fn(3, 3, |_, _| [1.0, 1.0, 1.0, 0.0]).bounds(), None);
        assert_eq!(Picture::from_fn(0, 0, |_, _| [1.0; 4]).bounds(), None);
    }

    #[test]
    fn a_shrunk_edge_takes_no_color_from_what_is_clear() {
        let edge = Picture::from_fn(2, 2, |x, _| if x == 0 { [1.0, 0.0, 0.0, 1.0] } else { [0.0; 4] });
        assert_eq!(edge.shrink(2).rgba(), [255, 0, 0, 128]);
    }

    /// Tasks that are ready after a few polls, in any order: the results are in the order of the tasks, no task
    /// is polled again after it is ready, and the first failure ends it.
    #[test]
    fn tasks_side_by_side_keep_their_order() {
        let run = |delays: Vec<u32>, fails: Option<usize>| {
            let tasks = delays.into_iter().enumerate().map(|(index, delay)| {
                let mut left = Some(delay);
                std::future::poll_fn(move |_| {
                    let polls = left.expect("it was ready before");
                    left = polls.checked_sub(1);
                    match left {
                        Some(_) => Poll::Pending,
                        None if fails == Some(index) => Poll::Ready(Err(index)),
                        None => Poll::Ready(Ok(index)),
                    }
                })
            });
            let mut waiting = std::pin::pin!(all(tasks));
            let mut context = std::task::Context::from_waker(std::task::Waker::noop());
            for polls in 1..100 {
                if let Poll::Ready(result) = waiting.as_mut().poll(&mut context) {
                    return (polls, result);
                }
            }
            panic!("it never ended")
        };
        assert_eq!(run(vec![3, 0, 5, 1], None), (6, Ok(vec![0, 1, 2, 3])));
        assert_eq!(run(vec![3, 0, 5, 1], Some(3)), (2, Err(3)));
        assert_eq!(run(vec![], None), (1, Ok(vec![])));
    }

    #[test]
    fn a_png_is_decoded_and_anything_else_is_an_error() {
        // One pixel of half clear orange.
        let mut file = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_raw(1, 1, vec![255, 128, 0, 127])
            .expect("one pixel")
            .write_to(&mut file, image::ImageFormat::Png)
            .expect("in memory");
        let picture = Picture::decode(file.get_ref()).expect("a png");
        assert_eq!((picture.width(), picture.height()), (1, 1));
        assert_eq!(picture.rgba(), [255, 128, 0, 127]);
        assert!(matches!(Picture::decode(b"no picture"), Err(PictureError::Decode(_))));
        assert!(matches!(Picture::load("assets/not-here.png"), Err(PictureError::Read(_))));
    }
}
