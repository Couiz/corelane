//! The application manifest a built program carries, as Windows reads it.
//!
//! A program with a manifest of its own takes nothing from a
//! `<program>.manifest` or a `<program>.local` beside it; one without is
//! told by either of them which libraries to load, from its own folder and
//! ahead of the Windows system folder. The manifest also says which rights
//! the program is started with. Both are worth a test of what was built,
//! since the manifest is put in by the linker and nothing in the sources
//! fails when it is left out.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::{env, fs, io, process, ptr};

use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::System::ApplicationInstallationAndServicing::{
    ACTCTX_RUN_LEVEL_AS_INVOKER, ACTCTX_RUN_LEVEL_HIGHEST_AVAILABLE,
    ACTCTX_RUN_LEVEL_REQUIRE_ADMIN, ACTCTX_RUN_LEVEL_UNSPECIFIED, ACTCTXW,
    ACTIVATION_CONTEXT_RUN_LEVEL_INFORMATION, CreateActCtxW, QueryActCtxW, ReleaseActCtx,
};
use windows_sys::Win32::System::SystemServices::RunlevelInformationInActivationContext;
use windows_sys::Win32::System::WindowsProgramming::ACTCTX_FLAG_RESOURCE_NAME_VALID;
use windows_sys::Win32::UI::WindowsAndMessaging::CREATEPROCESS_MANIFEST_RESOURCE_ID;

/// The rights a manifest has Windows start its program with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunLevel {
    /// The manifest names none.
    Unspecified,
    /// Those of whoever starts the program: `asInvoker`.
    AsInvoker,
    /// The most that whoever starts the program can be given:
    /// `highestAvailable`.
    HighestAvailable,
    /// Those of an administrator, asked for when the program is started:
    /// `requireAdministrator`.
    RequireAdministrator,
}

/// What an application manifest asks of Windows for its program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Requested {
    /// The rights the program is started with.
    pub run_level: RunLevel,
    /// Whether the program may drive the windows of programs that run with
    /// more rights than it has.
    pub ui_access: bool,
}

/// Reads what the application manifest inside `program` asks for.
///
/// Windows is asked, so the answer is its reading of the manifest and not
/// one of the text. Only the manifest in the file itself counts, the one
/// that keeps Windows from looking beside the program: asked about a
/// program that has none, Windows answers from a `<program>.manifest`
/// beside it, so the question is put about a copy that has a folder to
/// itself.
///
/// # Errors
///
/// Returns an error when the program cannot be copied, and the error
/// Windows gives when the file is not a program it can read, carries no
/// application manifest, or carries one Windows does not accept.
pub fn requested(program: &Path) -> io::Result<Requested> {
    let alone = Alone::copy_of(program)?;
    requested_by(&alone.program)
}

/// A copy of a program in a folder that holds nothing else. The folder is
/// removed when this is dropped.
struct Alone {
    folder: PathBuf,
    program: PathBuf,
}

impl Alone {
    fn copy_of(program: &Path) -> io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);

        let name = program
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the path names no file"))?;
        let folder = env::temp_dir().join(format!(
            "corelane-application-manifest-{}-{}",
            process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        // What an earlier process of the same number may have left goes
        // first; the folder is then made anew, or not at all.
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir(&folder)?;
        let alone = Self {
            program: folder.join(name),
            folder,
        };
        fs::copy(program, &alone.program)?;
        Ok(alone)
    }
}

impl Drop for Alone {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// Asks Windows what the manifest of `program` asks for: the one inside
/// it, or else the one beside it.
fn requested_by(program: &Path) -> io::Result<Requested> {
    let mut source: Vec<u16> = program.as_os_str().encode_wide().collect();
    if source.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the path has a zero in it",
        ));
    }
    source.push(0);

    let request = ACTCTXW {
        cbSize: size_of::<ACTCTXW>().try_into().map_err(io::Error::other)?,
        dwFlags: ACTCTX_FLAG_RESOURCE_NAME_VALID,
        lpSource: source.as_ptr(),
        // The resource of a program that Windows takes its manifest from,
        // named by number.
        lpResourceName: ptr::without_provenance(CREATEPROCESS_MANIFEST_RESOURCE_ID as usize),
        ..ACTCTXW::default()
    };
    // SAFETY: `request` says how large it is and which of its fields are
    // set, and `source` ends in a zero and outlives the call. The resource
    // name is a number, which the call does not follow as a pointer.
    let context = unsafe { CreateActCtxW(&raw const request) };
    if context == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }

    let mut answer = ACTIVATION_CONTEXT_RUN_LEVEL_INFORMATION::default();
    // SAFETY: `context` was just made and is not yet released, and
    // `answer` is valid for a write of the size that is given.
    let answered = unsafe {
        QueryActCtxW(
            0,
            context,
            ptr::null(),
            RunlevelInformationInActivationContext.cast_unsigned(),
            (&raw mut answer).cast::<c_void>(),
            size_of::<ACTIVATION_CONTEXT_RUN_LEVEL_INFORMATION>(),
            ptr::null_mut(),
        )
    };
    // Taken before the next call can put another in its place.
    let failure = io::Error::last_os_error();
    // SAFETY: `context` was made above, and this is the one place that
    // releases it.
    unsafe { ReleaseActCtx(context) };
    if answered == 0 {
        return Err(failure);
    }

    let run_level = match answer.RunLevel {
        ACTCTX_RUN_LEVEL_UNSPECIFIED => RunLevel::Unspecified,
        ACTCTX_RUN_LEVEL_AS_INVOKER => RunLevel::AsInvoker,
        ACTCTX_RUN_LEVEL_HIGHEST_AVAILABLE => RunLevel::HighestAvailable,
        ACTCTX_RUN_LEVEL_REQUIRE_ADMIN => RunLevel::RequireAdministrator,
        other => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Windows names a run level that is not known here: {other}"),
            ));
        }
    };
    Ok(Requested {
        run_level,
        ui_access: answer.UiAccess != 0,
    })
}
