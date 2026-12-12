//! The Typst compiler for the browser, standing in for the `typst` binary the
//! Typst plugin runs in the app. It compiles one source with the fonts Typst
//! bundles and nothing else: no system fonts, no files and no packages.
#![cfg(target_arch = "wasm32")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::OnceLock;

use typst::diag::{FileError, FileResult, Severity, SourceDiagnostic};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World, WorldExt};
use typst_layout::PagedDocument;
use wasm_bindgen::prelude::*;

/// When the running compile has to stop, as `Date.now()` bits; 0 for never.
static DEADLINE: AtomicU64 = AtomicU64::new(0);
static ALLOCATIONS: AtomicU32 = AtomicU32::new(0);

/// Typst has no way to cancel a compile, but it allocates all the time, so
/// the allocator looks at the clock now and then and traps once the deadline
/// has passed. A trap needs no allocation; the caller drops the instance.
struct Watchdog;

impl Watchdog {
    fn check() {
        let deadline = f64::from_bits(DEADLINE.load(Ordering::Relaxed));
        if deadline > 0.0
            && ALLOCATIONS
                .fetch_add(1, Ordering::Relaxed)
                .is_multiple_of(1024)
            && js_sys::Date::now() >= deadline
        {
            core::arch::wasm32::unreachable();
        }
    }
}

unsafe impl GlobalAlloc for Watchdog {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        Self::check();
        System.alloc(layout)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        Self::check();
        System.alloc_zeroed(layout)
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        Self::check();
        System.realloc(ptr, layout, new_size)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Watchdog = Watchdog;

/// What the CLI calls standard input in its diagnostics.
const STDIN: &str = "<stdin>";
/// The CLI's default resolution for PNG output.
const PNG_PPI: f64 = 144.0;

struct Fonts {
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
}

fn fonts() -> &'static Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    FONTS.get_or_init(|| {
        let fonts: Vec<Font> = typst_assets::fonts()
            .flat_map(|data| Font::iter(Bytes::new(data)))
            .collect();
        Fonts {
            book: LazyHash::new(FontBook::from_fonts(&fonts)),
            fonts,
        }
    })
}

/// One id for every compile: ids are interned for good, and at most 2^16 of
/// them exist.
fn stdin_id() -> FileId {
    static ID: OnceLock<FileId> = OnceLock::new();
    *ID.get_or_init(|| {
        FileId::unique(RootedPath::new(
            VirtualRoot::Project,
            VirtualPath::new("main.typ").expect("a valid path"),
        ))
    })
}

fn library() -> &'static LazyHash<Library> {
    static LIBRARY: OnceLock<LazyHash<Library>> = OnceLock::new();
    LIBRARY.get_or_init(|| LazyHash::new(Library::default()))
}

struct Stdin {
    source: Source,
}

impl World for Stdin {
    fn library(&self) -> &LazyHash<Library> {
        library()
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &fonts().book
    }

    fn main(&self) -> FileId {
        self.source.id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.source.id() {
            Ok(self.source.clone())
        } else {
            Err(unavailable(id))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if id == self.source.id() {
            Ok(Bytes::from_string(self.source.clone()))
        } else {
            Err(unavailable(id))
        }
    }

    fn font(&self, index: usize) -> Option<Font> {
        fonts().fonts.get(index).cloned()
    }

    fn today(&self, offset: Option<Duration>) -> Option<Datetime> {
        let now = js_sys::Date::new_0();
        let (year, month, day) = match offset {
            None => (now.get_full_year(), now.get_month(), now.get_date()),
            Some(offset) => {
                let shifted = js_sys::Date::new(&JsValue::from_f64(
                    now.get_time() + offset.hours() * 3_600_000.0,
                ));
                (
                    shifted.get_utc_full_year(),
                    shifted.get_utc_month(),
                    shifted.get_utc_date(),
                )
            }
        };
        Datetime::from_ymd(year as i32, month as u8 + 1, day as u8)
    }
}

fn unavailable(id: FileId) -> FileError {
    FileError::Other(Some(
        match id.get().root() {
            VirtualRoot::Package(package) => {
                format!("packages are not available in the browser: {package}")
            }
            VirtualRoot::Project => format!(
                "only the document itself is available in the browser, not {}",
                id.get().vpath().get_without_slash()
            ),
        }
        .into(),
    ))
}

/// One diagnostic as the CLI prints it, closely enough for the plugin, which
/// starts a new message at each `error:` or `warning:` line.
fn report(world: &Stdin, diagnostic: &SourceDiagnostic, out: &mut String) {
    let label = match diagnostic.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
    };
    out.push_str(&format!("{label}: {}\n", diagnostic.message));
    if let Some((line, column)) = world
        .range(diagnostic.span)
        .and_then(|range| world.source.lines().byte_to_line_column(range.start))
    {
        out.push_str(&format!("  ┌─ {STDIN}:{}:{}\n", line + 1, column + 1));
    }
    for hint in &diagnostic.hints {
        out.push_str(&format!("  = hint: {}\n", hint.v));
    }
}

/// What a run of `typst compile` would have produced.
#[wasm_bindgen(getter_with_clone)]
pub struct Compiled {
    pub status: i32,
    pub output: Vec<u8>,
    pub stderr: String,
}

/// Compile `source` to `format` (`pdf`, `png` or `svg`). PNG and SVG take
/// the 1-based `page`, as `--pages` does for one page. Past `deadline`, a
/// `Date.now()` time, the compile traps.
#[wasm_bindgen]
pub fn compile(source: &str, format: &str, page: Option<u32>, deadline: Option<f64>) -> Compiled {
    let deadline = deadline.filter(|ms| *ms > 0.0).unwrap_or(0.0);
    DEADLINE.store(deadline.to_bits(), Ordering::Relaxed);
    let compiled = compile_once(source, format, page);
    DEADLINE.store(0, Ordering::Relaxed);
    // The instance lives as long as the Worker, so drop what earlier
    // compiles memoized, as `typst watch` does between compiles.
    typst::comemo::evict(10);
    compiled
}

fn compile_once(source: &str, format: &str, page: Option<u32>) -> Compiled {
    let world = Stdin {
        source: Source::new(stdin_id(), source.to_string()),
    };
    let mut stderr = String::new();
    let warned = typst::compile::<PagedDocument>(&world);
    for warning in &warned.warnings {
        report(&world, warning, &mut stderr);
    }
    let failed = |errors: &[SourceDiagnostic], mut stderr: String| {
        for error in errors.iter() {
            report(&world, error, &mut stderr);
        }
        Compiled {
            status: 1,
            output: Vec::new(),
            stderr,
        }
    };
    let document = match warned.output {
        Ok(document) => document,
        Err(errors) => return failed(errors.as_slice(), stderr),
    };
    let output = match format {
        "pdf" => match typst_pdf::pdf(&document, &typst_pdf::PdfOptions::default()) {
            Ok(bytes) => bytes,
            Err(errors) => return failed(errors.as_slice(), stderr),
        },
        "png" | "svg" => {
            let index = page.unwrap_or(1).saturating_sub(1) as usize;
            let Some(page) = document.pages().get(index) else {
                stderr.push_str("error: page is out of range\n");
                return Compiled {
                    status: 1,
                    output: Vec::new(),
                    stderr,
                };
            };
            if format == "svg" {
                typst_svg::svg(page, &typst_svg::SvgOptions::default()).into_bytes()
            } else {
                let options = typst_render::RenderOptions {
                    pixel_per_pt: (PNG_PPI / 72.0).into(),
                    ..Default::default()
                };
                match typst_render::render(page, &options).encode_png() {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        stderr.push_str(&format!("error: {error}\n"));
                        return Compiled {
                            status: 1,
                            output: Vec::new(),
                            stderr,
                        };
                    }
                }
            }
        }
        other => {
            stderr.push_str(&format!("error: unsupported format {other}\n"));
            return Compiled {
                status: 2,
                output: Vec::new(),
                stderr,
            };
        }
    };
    Compiled {
        status: 0,
        output,
        stderr,
    }
}
