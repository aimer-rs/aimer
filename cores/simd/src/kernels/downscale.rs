/// Averages a `source_width` x `source_height` RGBA8 image down to `width` x
/// `height`.
///
/// Every output pixel is the mean of the block of source pixels it covers (a
/// box filter), with colors weighted by alpha so that a transparent pixel's
/// color, which is meaningless, cannot darken the edge of a shape. A fully
/// transparent block gives four zero bytes. Alpha and colors are rounded to
/// the nearest integer.
///
/// This is a scalar loop on every target: a block is usually only a few pixels
/// wide. It is neither generic nor `#[inline]` so that debug builds, where it
/// would otherwise take hundreds of milliseconds for a photo, run it optimized.
///
/// # Panics
///
/// Panics if `source` is not `source_width * source_height * 4` bytes, or if
/// the target is empty or larger than the source in either dimension.
///
/// ```
/// let black_and_white = [0, 0, 0, 255, 255, 255, 255, 255];
/// let gray = aimer_simd::kernels::downscale_rgba8(&black_and_white, 2, 1, 1, 1);
/// assert_eq!(gray, [128, 128, 128, 255]);
/// ```
pub fn downscale_rgba8(
    source: &[u8],
    source_width: u32,
    source_height: u32,
    width: u32,
    height: u32,
) -> Vec<u8> {
    let (source_width, source_height) = (source_width as usize, source_height as usize);
    let (width, height) = (width as usize, height as usize);
    assert_eq!(
        source.len(),
        source_width * source_height * 4,
        "source length does not match its size"
    );
    assert!(
        (1..=source_width).contains(&width) && (1..=source_height).contains(&height),
        "downscale_rgba8 only makes images smaller"
    );

    // The source columns each output column averages: `[start, end)`, never empty.
    let columns: Vec<(usize, usize)> = (0..width)
        .map(|x| {
            let start = x * source_width / width;
            let end = ((x + 1) * source_width).div_ceil(width).clamp(start + 1, source_width);
            (start, end)
        })
        .collect();

    let mut output = vec![0_u8; width * height * 4];
    for (y, output_row) in output.chunks_exact_mut(width * 4).enumerate() {
        let top = y * source_height / height;
        let bottom = ((y + 1) * source_height).div_ceil(height).clamp(top + 1, source_height);
        for (pixel, &(left, right)) in output_row.chunks_exact_mut(4).zip(&columns) {
            // Sums of `channel * alpha`, of alpha, and the number of pixels.
            let (mut red, mut green, mut blue, mut alpha, mut count) = (0_u64, 0_u64, 0_u64, 0_u64, 0_u64);
            for row in top..bottom {
                let start = (row * source_width + left) * 4;
                let end = (row * source_width + right) * 4;
                let block = &source[start..end];
                let mut at = 0;
                while at < block.len() {
                    let a = block[at + 3] as u64;
                    red += block[at] as u64 * a;
                    green += block[at + 1] as u64 * a;
                    blue += block[at + 2] as u64 * a;
                    alpha += a;
                    at += 4;
                }
                count += (right - left) as u64;
            }
            if alpha == 0 {
                continue; // fully transparent: the zeroed pixel
            }
            pixel[0] = ((red + alpha / 2) / alpha) as u8;
            pixel[1] = ((green + alpha / 2) / alpha) as u8;
            pixel[2] = ((blue + alpha / 2) / alpha) as u8;
            pixel[3] = ((alpha + count / 2) / count) as u8;
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::downscale_rgba8;

    /// The definition, one output pixel at a time: the alpha-weighted mean of
    /// every source pixel in the block it covers.
    fn reference(source: &[u8], sw: usize, sh: usize, w: usize, h: usize) -> Vec<u8> {
        let mut output = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let (mut color, mut alpha, mut count) = ([0_u64; 3], 0_u64, 0_u64);
                for row in y * sh / h..((y + 1) * sh).div_ceil(h) {
                    for column in x * sw / w..((x + 1) * sw).div_ceil(w) {
                        let at = (row * sw + column) * 4;
                        let a = u64::from(source[at + 3]);
                        for channel in 0..3 {
                            color[channel] += u64::from(source[at + channel]) * a;
                        }
                        alpha += a;
                        count += 1;
                    }
                }
                if alpha == 0 {
                    output.extend_from_slice(&[0; 4]);
                    continue;
                }
                output.extend(color.map(|sum| ((sum + alpha / 2) / alpha) as u8));
                output.push(((alpha + count / 2) / count) as u8);
            }
        }
        output
    }

    #[test]
    fn downscale_matches_the_block_mean_definition_for_every_small_size() {
        for source_width in 1..=7_u32 {
            for source_height in 1..=6_u32 {
                let source: Vec<u8> = (0..source_width * source_height * 4)
                    .map(|index| match index % 4 {
                        // Include fully transparent pixels and partial alpha.
                        3 => [0, 1, 128, 255, 255][(index / 4 % 5) as usize],
                        _ => (index * 73 % 256) as u8,
                    })
                    .collect();
                for width in 1..=source_width {
                    for height in 1..=source_height {
                        assert_eq!(
                            downscale_rgba8(&source, source_width, source_height, width, height),
                            reference(
                                &source,
                                source_width as usize,
                                source_height as usize,
                                width as usize,
                                height as usize,
                            ),
                            "{source_width}x{source_height} -> {width}x{height}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    #[should_panic(expected = "only makes images smaller")]
    fn downscale_refuses_to_enlarge() {
        downscale_rgba8(&[0; 4], 1, 1, 2, 1);
    }

    #[test]
    #[should_panic(expected = "only makes images smaller")]
    fn downscale_refuses_an_empty_target() {
        downscale_rgba8(&[0; 4], 1, 1, 0, 1);
    }

    #[test]
    #[should_panic(expected = "source length")]
    fn downscale_refuses_a_source_of_the_wrong_length() {
        downscale_rgba8(&[0; 3], 1, 1, 1, 1);
    }
}
