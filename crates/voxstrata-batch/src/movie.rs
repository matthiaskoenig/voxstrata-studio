//! A movie of a document over a run of output times: an MP4 through an ffmpeg process where
//! ffmpeg is on the PATH, numbered PNG frames otherwise (design, "Deployment modes").

use std::io::Write;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use voxstrata_doc::Document;
use voxstrata_render::Gpu;

use crate::{Batch, BatchError, Progress};

/// What a movie was written as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MovieOutput {
    /// An MP4 (H.264) at the path asked for.
    Mp4(PathBuf),
    /// No ffmpeg: a directory beside it of `frame_00001.png`, ...
    Frames(PathBuf),
}

/// Where the frames go without ffmpeg: `out` without its extension, `_frames`.
pub fn frames_dir(out: &Path) -> PathBuf {
    let stem = out
        .file_stem()
        .map_or_else(|| "movie".into(), |s| s.to_string_lossy().into_owned());
    out.with_file_name(format!("{stem}_frames"))
}

/// The ffmpeg on the PATH, where there is one.
pub fn ffmpeg() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(name))
            .find(|p| p.is_file())
    })
}

/// The movie of `doc` at `size` pixels over output times `times` (indices), `fps` frames a
/// second, written to `out`. `progress` hears of each frame (its index and the count).
pub async fn movie(
    gpu: &Gpu,
    doc: &Document,
    size: [u32; 2],
    times: RangeInclusive<u32>,
    fps: u32,
    out: &Path,
    progress: &mut Progress<'_>,
) -> Result<MovieOutput, BatchError> {
    let mut batch = Batch::open(gpu, doc).await?;
    movie_of(&mut batch, size, times, fps, out, progress).await
}

/// [`movie`] of a batch already open (Studio's export).
pub async fn movie_of(
    batch: &mut Batch,
    size: [u32; 2],
    times: RangeInclusive<u32>,
    fps: u32,
    out: &Path,
    progress: &mut Progress<'_>,
) -> Result<MovieOutput, BatchError> {
    let all = batch.times();
    let last = all.len().saturating_sub(1) as u32;
    if all.is_empty() || *times.start() > last || times.start() > times.end() {
        return Err(BatchError::Document(format!(
            "times: {}:{} is not within 0:{last}",
            times.start(),
            times.end()
        )));
    }
    let times: Vec<f64> = (*times.start()..=(*times.end()).min(last))
        .map(|i| all[i as usize])
        .collect();
    let fps = fps.max(1);
    match ffmpeg() {
        Some(ffmpeg) => {
            // H.264 in yuv420p wants even sides
            let even = [size[0] & !1, size[1] & !1].map(|s| s.max(2));
            let mut child = Command::new(ffmpeg)
                .args([
                    "-y",
                    "-loglevel",
                    "error",
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "rgba",
                    "-s",
                ])
                .arg(format!("{}x{}", even[0], even[1]))
                .args([
                    "-r",
                    &fps.to_string(),
                    "-i",
                    "-",
                    "-c:v",
                    "libx264",
                    "-pix_fmt",
                    "yuv420p",
                ])
                .args(["-movflags", "+faststart"])
                .arg(out)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| BatchError::Output(format!("ffmpeg: {e}")))?;
            let mut stdin = child.stdin.take().expect("ffmpeg's input");
            for (i, &t) in times.iter().enumerate() {
                let frame = batch.frame(even, Some(t)).await?;
                stdin
                    .write_all(frame.as_raw())
                    .map_err(|e| BatchError::Output(format!("ffmpeg: {e}")))?;
                progress(i + 1, times.len());
            }
            drop(stdin);
            let done = child
                .wait_with_output()
                .map_err(|e| BatchError::Output(format!("ffmpeg: {e}")))?;
            if !done.status.success() {
                return Err(BatchError::Output(format!(
                    "ffmpeg: {}",
                    String::from_utf8_lossy(&done.stderr).trim()
                )));
            }
            Ok(MovieOutput::Mp4(out.to_path_buf()))
        }
        None => {
            let dir = frames_dir(out);
            std::fs::create_dir_all(&dir)
                .map_err(|e| BatchError::Output(format!("{}: {e}", dir.display())))?;
            for (i, &t) in times.iter().enumerate() {
                let frame = batch.frame(size, Some(t)).await?;
                let path = dir.join(format!("frame_{:05}.png", i + 1));
                frame
                    .save(&path)
                    .map_err(|e| BatchError::Output(format!("{}: {e}", path.display())))?;
                progress(i + 1, times.len());
            }
            Ok(MovieOutput::Frames(dir))
        }
    }
}
