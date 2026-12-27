use std::io::{self, BufRead};

use crate::{Cube, Result, cube, sample};

const BLANKS: [char; 2] = [' ', '\t'];

/// Splits off the first token, skipping any run of blanks after it.
pub(crate) fn split_token(s: &str) -> Option<(&str, &str)> {
    let (token, rest) = s.split_once(BLANKS)?;
    Some((token, rest.trim_start_matches(BLANKS)))
}

fn parse_rgb(s: &str) -> Result<[f32; 3]> {
    let mut tokens = s.split(BLANKS).filter(|token| !token.is_empty());
    let (Some(r), Some(g), Some(b), None) =
        (tokens.next(), tokens.next(), tokens.next(), tokens.next())
    else {
        return Err(format!("invalid rgb in line: {s}").into());
    };
    Ok([r.parse()?, g.parse()?, b.parse()?])
}

fn read_line(reader: &mut impl BufRead, line: &mut String) -> Result<()> {
    line.clear();
    if reader.read_line(line)? == 0 {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
    }
    Ok(())
}

/// Fills `rgbs` from `len` on, leaving the reader right after the last sample line.
fn read_samples(
    reader: &mut impl BufRead,
    rgbs: &mut [f32],
    mut len: usize,
    line: &mut String,
    meta: &mut Meta,
) -> Result<()> {
    while len < rgbs.len() {
        let buf = match reader.fill_buf() {
            Ok(buf) => buf,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        };
        let mut pos = 0;
        while len < rgbs.len() {
            let Some((rgb, next)) = sample::line(buf, pos) else {
                break;
            };
            rgbs[len..len + 3].copy_from_slice(&rgb);
            len += 3;
            pos = next;
        }
        reader.consume(pos);
        if len == rgbs.len() {
            break;
        }

        // Comments, unusual numbers, and lines crossing the end of the buffer.
        read_line(reader, line)?;
        let s = line.trim();
        if s.is_empty() || s.starts_with('#') {
            meta.parse_line(s)?;
        } else if s.contains(BLANKS) {
            rgbs[len..len + 3].copy_from_slice(&parse_rgb(s)?);
            len += 3;
        }
    }
    Ok(())
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Meta {
    title: Option<String>,
    comments: String,
    in_video_range: bool,
    out_video_range: bool,
    domain_min: Option<[f32; 3]>,
    domain_max: Option<[f32; 3]>,
    size: Option<u16>,
}

/// Maximum declared sizes accepted by full parsing, checked before allocating each table.
/// A zero limit disables that table dimension, including a 1D shaper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseLimits {
    /// Maximum entry count for a 1D table or shaper.
    pub max_1d_size: u16,
    /// Maximum edge length of a 3D table.
    pub max_3d_size: u16,
}

impl Default for ParseLimits {
    fn default() -> Self {
        Self {
            max_1d_size: u16::MAX,
            max_3d_size: u16::MAX,
        }
    }
}

impl ParseLimits {
    fn size(value: &str, limit: u16, directive: &str) -> Result<u16> {
        let size = value.parse()?;
        if size < 2 || size > limit {
            return Err(format!("{directive} {size} outside allowed range 2..={limit}").into());
        }
        Ok(size)
    }
}

pub struct Lut {
    meta: Meta,
    cube: Cube,
    shaper: Option<Cube>,
}

impl Meta {
    /// The size declared by `LUT_3D_SIZE`, or `None` for a 1D-only LUT.
    pub fn size(&self) -> Option<u16> {
        self.size
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn comments(&self) -> &str {
        &self.comments
    }

    pub fn in_video_range(&self) -> bool {
        self.in_video_range
    }

    pub fn out_video_range(&self) -> bool {
        self.out_video_range
    }

    pub fn domain_min(&self) -> Option<&[f32; 3]> {
        self.domain_min.as_ref()
    }

    pub fn domain_max(&self) -> Option<&[f32; 3]> {
        self.domain_max.as_ref()
    }

    fn parse_line(&mut self, s: &str) -> Result<bool> {
        if s.is_empty() {
            return Ok(true);
        }
        if s.starts_with('#') {
            if !self.comments.is_empty() {
                self.comments.push('\n');
            }
            self.comments.push_str(s);
            return Ok(true);
        }
        let Some((key, value)) = split_token(s) else {
            return Ok(false);
        };
        match key {
            "TITLE" => self.title = Some(value.to_owned()),
            // Blackmagic's own LUTs use this instead of TITLE
            "BMD_TITLE" => {
                self.title.get_or_insert_with(|| value.to_owned());
            }
            "LUT_IN_VIDEO_RANGE" => self.in_video_range = true,
            "LUT_OUT_VIDEO_RANGE" => self.out_video_range = true,
            "DOMAIN_MIN" | "DOMAIN_MAX" => {
                let rgb = parse_rgb(value)?;
                if key == "DOMAIN_MIN" {
                    self.domain_min = Some(rgb);
                } else {
                    self.domain_max = Some(rgb);
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

impl Lut {
    pub fn meta(&self) -> &Meta {
        &self.meta
    }

    pub fn title(&self) -> Option<&str> {
        self.meta.title()
    }

    pub fn comments(&self) -> &str {
        self.meta.comments()
    }

    pub fn in_video_range(&self) -> bool {
        self.meta.in_video_range()
    }

    pub fn out_video_range(&self) -> bool {
        self.meta.out_video_range()
    }

    pub fn cube(&self) -> &Cube {
        &self.cube
    }

    pub fn shaper(&self) -> Option<&Cube> {
        self.shaper.as_ref()
    }

    pub fn domain_min(&self) -> Option<&[f32; 3]> {
        self.meta.domain_min()
    }

    pub fn domain_max(&self) -> Option<&[f32; 3]> {
        self.meta.domain_max()
    }

    /// Parses header metadata without allocating cubes or parsing sample values.
    /// Stops after reading the first sample line, or at the end of the reader.
    /// Comments following sample data are not included.
    pub fn parse_meta(reader: &mut impl BufRead) -> Result<Meta> {
        let mut meta = Meta::default();
        let mut line = String::with_capacity(100);
        loop {
            line.clear();
            if reader.read_line(&mut line)? == 0 {
                return Ok(meta);
            }
            let s = line.trim();
            if meta.parse_line(s)? {
                continue;
            }
            let key = split_token(s).map_or(s, |(key, _)| key);
            match key {
                "LUT_3D_SIZE" => {
                    let (_, value) = split_token(s).ok_or("missing LUT_3D_SIZE value")?;
                    meta.size = Some(value.parse()?);
                }
                "LUT_1D_SIZE" | "LUT_1D_INPUT_RANGE" | "LUT_3D_INPUT_RANGE" => {}
                _ => return Ok(meta),
            }
        }
    }

    /// Parses a LUT with the format's representable size limits.
    /// Use [`Self::parse_with_limits`] to cap table allocations for untrusted input.
    pub fn parse(reader: &mut impl BufRead) -> Result<Self> {
        Self::parse_with_limits(reader, ParseLimits::default())
    }

    /// Parses samples and metadata in one pass, checking every size declaration before
    /// allocating a table. Limits apply to both standalone tables and optional shapers.
    /// Table sizes must be at least 2; setting a limit to 0 disallows that dimension.
    /// Metadata-only parsing remains unrestricted because it does not allocate tables.
    pub fn parse_with_limits(reader: &mut impl BufRead, limits: ParseLimits) -> Result<Self> {
        let mut meta = Meta::default();
        let mut possible_shaper = false;
        let mut cube: Option<Cube> = None;
        let mut shaper: Option<Cube> = None;

        let mut line = String::with_capacity(100);
        let first = loop {
            read_line(reader, &mut line)?;
            // remove '\n' and spaces at the end and start
            let s = line.trim();
            if meta.parse_line(s)? {
                continue;
            }
            let Some((a, b)) = split_token(s) else {
                if matches!(s, "LUT_1D_INPUT_RANGE" | "LUT_3D_INPUT_RANGE") {
                    return Err(format!("missing {s} value").into());
                }
                continue;
            };
            match a {
                "LUT_1D_SIZE" if possible_shaper => {
                    let size = ParseLimits::size(b, limits.max_1d_size, a)?;
                    shaper = cube.take();
                    cube = Some(Cube::one_d(size));
                }
                "LUT_1D_SIZE" => {
                    let size = ParseLimits::size(b, limits.max_1d_size, a)?;
                    possible_shaper = true;
                    cube = Some(Cube::one_d(size));
                }
                "LUT_3D_SIZE" => {
                    let size = ParseLimits::size(b, limits.max_3d_size, a)?;
                    meta.size = Some(size);
                    if possible_shaper {
                        shaper = cube.take();
                    }
                    cube = Some(Cube::three_d(size));
                }
                "LUT_1D_INPUT_RANGE" | "LUT_3D_INPUT_RANGE" => {
                    // Both sizes may precede both ranges, so match on the dimension.
                    let dim = if a == "LUT_1D_INPUT_RANGE" { 1 } else { 3 };
                    let mut tables = cube.iter_mut().chain(shaper.iter_mut());
                    let Some(c) = tables.find(|c| c.dim == dim) else {
                        return Err(format!("Unexpected input range: {s}").into());
                    };
                    c.set_input_range(Some(cube::parse_input_range(b)?));
                }
                _ => break parse_rgb(s)?,
            }
        };

        let Some(mut cube) = cube else {
            return Err(io::Error::from(io::ErrorKind::InvalidData).into());
        };
        // The first sample belongs to the shaper when there is one.
        let rgbs = shaper.as_mut().map_or(&mut cube.rgbs, |s| &mut s.rgbs);
        rgbs[..3].copy_from_slice(&first);
        read_samples(reader, rgbs, 3, &mut line, &mut meta)?;
        if shaper.is_some() {
            read_samples(reader, &mut cube.rgbs, 0, &mut line, &mut meta)?;
        }
        Ok(Self { meta, cube, shaper })
    }
}
