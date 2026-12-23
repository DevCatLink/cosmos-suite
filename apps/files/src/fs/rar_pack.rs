//! Writes .rar files (RAR 5) without WinRAR. The packing is done by the open-source crate `rars`
//! (Apache-2.0), which was written from the format alone: its authors rule out reading UnRAR's
//! source. Keep it that way here too: UnRAR's licence doesn't allow its code to be used for making
//! archives, so nothing from vendor/unrar belongs in this file. UnRAR only reads the finished
//! archive back (rar::check), as it reads any other .rar.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use rars::{ArchiveVersion, Builder, EntrySource, Timestamp, WriteOperation, WriteProgress, WriteProgressEvent, WriterResources};

use super::rar::Fail;
use super::zip::{Progress, collect};

struct Report(Arc<Progress>);

impl WriteProgress for Report {
    fn report(&self, event: WriteProgressEvent<'_>) {
        if let WriteProgressEvent::Advanced { operation: WriteOperation::Compression, completed_bytes, .. } = event {
            self.0.done.fetch_max(completed_bytes, Ordering::Relaxed);
        }
    }
    fn is_cancelled(&self) -> bool { self.0.cancel.load(Ordering::Relaxed) }
}

/// Pack `sources` into the new archive `dest`. It gets its name only once it is complete and was
/// read back without an error, so there is never a half or broken .rar.
pub fn create(sources: &[PathBuf], dest: &Path, prog: &Arc<Progress>) -> Result<String, Fail> {
    let mut unread = Vec::new();
    let files = collect(sources, &mut unread);
    if let Some((p, e)) = unread.first() { return Err(format!("{}: {e}", p.file_name().unwrap_or(p.as_os_str()).to_string_lossy()).into()); }
    // level 2 of 5: about three times as fast as the usual 3, and the archive is only a tenth bigger
    let mut b = Builder::new(ArchiveVersion::Rar50).compression_level(Some(2));
    let (mut total, mut count) = (0u64, 0usize);
    for (path, name, is_dir) in &files {
        use std::os::windows::fs::MetadataExt;
        if prog.cancel.load(Ordering::Relaxed) { return Err("Cancelled".into()); }
        let about = |e: String| Fail::Text(format!("{}: {e}", path.file_name().unwrap_or(path.as_os_str()).to_string_lossy()));
        let md = std::fs::metadata(path).map_err(|e| about(e.to_string()))?;
        let time = md.modified().ok().and_then(|t| Timestamp::try_from(t).ok());
        let bytes = name.trim_end_matches('/').as_bytes().to_vec();
        // read-only, hidden, system, archive
        let attr = (md.file_attributes() & 0x27) as u64 | if *is_dir { 0x10 } else { 0 };
        if *is_dir { b.add_directory(bytes, time, None) } else {
            total += md.len();
            b.add_source(bytes, EntrySource::from_path(path), time, None)
        }.and_then(|_| b.set_dos_attributes_by_id(count, attr)).map_err(|e| about(e.to_string()))?;
        count += 1;
    }
    prog.total.store(total.max(1), Ordering::Relaxed);

    // cores the rest of the PC can go on with, and the same low priority as this thread
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).div_ceil(2);
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).stack_size(8 << 20).start_handler(|_| crate::power::background_thread()).build()
        .map_err(|e| Fail::Text(e.to_string()))?;
    let part = super::unique_name(dest.parent().unwrap_or(Path::new("")), &format!("{}.part", dest.file_name().unwrap_or_default().to_string_lossy()));
    let resources = WriterResources::default().with_temp_dir(std::env::temp_dir());
    let mut out = std::fs::File::create_new(&part).map_err(|e| Fail::Text(e.to_string()))?;
    let r = pool.install(|| b.write_to(&mut out, &resources, Some(&Report(prog.clone()))));
    drop(out);
    let r = r.map_err(|e| Fail::Text(if prog.cancel.load(Ordering::Relaxed) { "Cancelled".into() } else { e.to_string() }))
        .and_then(|_| { prog.done.store(total, Ordering::Relaxed); super::rar::check(&part, count, total, prog) })
        // (without "replace": whatever another program put there meanwhile stays)
        .and_then(|_| unsafe { windows::Win32::Storage::FileSystem::MoveFileExW(&super::long_path(&part), &super::long_path(dest), Default::default()) }.map_err(|e| e.message().to_string().into()));
    if r.is_err() { let _ = std::fs::remove_file(&part); }
    r.map(|_| format!("Created {}", dest.file_name().unwrap_or_default().to_string_lossy()))
}
