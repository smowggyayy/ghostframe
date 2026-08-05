#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;

use eframe::egui;
use egui::{Color32, Margin, RichText, Rounding, Stroke};
use exif::{Context as ExifContext, In, Tag};

mod theme {
    use super::Color32;

    pub const BG: Color32 = Color32::from_rgb(22, 23, 30);
    pub const PANEL: Color32 = Color32::from_rgb(29, 31, 40);
    pub const PANEL_ALT: Color32 = Color32::from_rgb(37, 39, 51);
    pub const STROKE: Color32 = Color32::from_rgb(50, 53, 68);

    pub const ACCENT: Color32 = Color32::from_rgb(99, 132, 245);
    pub const DANGER: Color32 = Color32::from_rgb(226, 76, 86);
    pub const WARNING: Color32 = Color32::from_rgb(235, 158, 52);
    pub const SUCCESS: Color32 = Color32::from_rgb(70, 197, 132);

    pub const TEXT: Color32 = Color32::from_rgb(232, 233, 238);
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(148, 151, 166);
}

fn configure_style(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.override_text_color = Some(theme::TEXT);
    visuals.window_fill = theme::BG;
    visuals.panel_fill = theme::BG;
    visuals.faint_bg_color = theme::PANEL_ALT;
    visuals.extreme_bg_color = theme::PANEL_ALT;
    visuals.code_bg_color = theme::PANEL_ALT;

    visuals.widgets.noninteractive.bg_fill = theme::PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, theme::STROKE);
    visuals.widgets.noninteractive.rounding = Rounding::same(8.0);

    visuals.widgets.inactive.bg_fill = theme::PANEL_ALT;
    visuals.widgets.inactive.rounding = Rounding::same(8.0);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, theme::TEXT);

    visuals.widgets.hovered.bg_fill = theme::PANEL_ALT.gamma_multiply(1.35);
    visuals.widgets.hovered.rounding = Rounding::same(8.0);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, theme::ACCENT);

    visuals.widgets.active.rounding = Rounding::same(8.0);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, theme::ACCENT);

    visuals.selection.bg_fill = theme::ACCENT.gamma_multiply(0.45);
    visuals.selection.stroke = Stroke::new(1.0_f32, theme::ACCENT);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(14.0, 8.0);
    style.spacing.window_margin = Margin::same(12.0);
    style
        .text_styles
        .insert(egui::TextStyle::Heading, egui::FontId::new(19.0, egui::FontFamily::Proportional));
    style
        .text_styles
        .insert(egui::TextStyle::Body, egui::FontId::new(14.0, egui::FontFamily::Proportional));
    style
        .text_styles
        .insert(egui::TextStyle::Button, egui::FontId::new(14.0, egui::FontFamily::Proportional));
    ctx.set_style(style);
}

/// A push-button filled with a solid accent color, for the primary toolbar actions.
/// Lightens slightly on hover via a translucent overlay painted after the button.
fn colored_button(ui: &mut egui::Ui, text: &str, fill: Color32, enabled: bool) -> egui::Response {
    let widget = egui::Button::new(RichText::new(text).color(Color32::WHITE).strong())
        .fill(fill)
        .rounding(Rounding::same(8.0))
        .stroke(Stroke::NONE)
        .min_size(egui::vec2(0.0, 32.0));
    let response = ui.add_enabled(enabled, widget);
    if enabled && response.hovered() {
        ui.painter()
            .rect_filled(response.rect, Rounding::same(8.0), Color32::from_white_alpha(28));
    }
    response
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum PrivacyLevel {
    None,
    Medium,
    High,
}

struct ExifField {
    tag: String,
    value: String,
    privacy: PrivacyLevel,
    is_gps: bool,
}

struct ImageEntry {
    path: PathBuf,
    texture: Option<egui::TextureHandle>,
    image_size: (u32, u32),
    file_size: u64,
    fields: Vec<ExifField>,
    has_metadata: bool,
    high_risk_count: usize,
    medium_risk_count: usize,
    has_gps: bool,
    cleaned_to: Option<PathBuf>,
    removed_fields: Vec<String>,
    load_error: Option<String>,
    is_video: bool,
}

impl ImageEntry {
    fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| self.path.display().to_string())
    }
}

fn privacy_level_for(tag: Tag) -> PrivacyLevel {
    if tag.context() == ExifContext::Gps {
        return PrivacyLevel::High;
    }
    match tag {
        Tag::BodySerialNumber
        | Tag::LensSerialNumber
        | Tag::CameraOwnerName
        | Tag::ImageUniqueID
        | Tag::Artist => PrivacyLevel::High,
        Tag::Make
        | Tag::Model
        | Tag::LensMake
        | Tag::LensModel
        | Tag::Software
        | Tag::DateTimeOriginal
        | Tag::DateTimeDigitized
        | Tag::UserComment => PrivacyLevel::Medium,
        _ => PrivacyLevel::None,
    }
}

/// Reads and formats every EXIF field in a file, sorted highest-privacy-risk first.
/// Shared by the initial load (for display) and the post-cleanup re-scan (for the
/// before/after removed-fields summary), so both always agree on field identity.
fn read_exif_fields(path: &Path) -> Vec<ExifField> {
    let mut fields = Vec::new();

    if let Ok(file) = fs::File::open(path) {
        let mut bufreader = std::io::BufReader::new(&file);
        if let Ok(exif_data) = exif::Reader::new().read_from_container(&mut bufreader) {
            for f in exif_data.fields() {
                let privacy = privacy_level_for(f.tag);
                let scope = if f.ifd_num == In::THUMBNAIL {
                    "thumbnail"
                } else {
                    "primary"
                };
                fields.push(ExifField {
                    tag: format!("{} ({scope})", f.tag),
                    value: f.display_value().with_unit(&exif_data).to_string(),
                    privacy,
                    is_gps: f.tag.context() == ExifContext::Gps,
                });
            }
            fields.sort_by(|a, b| b.privacy.cmp(&a.privacy).then(a.tag.cmp(&b.tag)));
        }
    }

    fields
}

fn video_tag_label(tag: nom_exif::TrackInfoTag) -> &'static str {
    use nom_exif::TrackInfoTag;
    match tag {
        TrackInfoTag::Make => "Make",
        TrackInfoTag::Model => "Model",
        TrackInfoTag::Software => "Software",
        TrackInfoTag::CreateDate => "Create Date",
        TrackInfoTag::DurationMs => "Duration (ms)",
        TrackInfoTag::Width => "Width",
        TrackInfoTag::Height => "Height",
        TrackInfoTag::GpsIso6709 => "GPS Location",
        TrackInfoTag::Author => "Author",
        _ => "Other",
    }
}

fn video_privacy_level(tag: nom_exif::TrackInfoTag) -> PrivacyLevel {
    use nom_exif::TrackInfoTag;
    match tag {
        TrackInfoTag::GpsIso6709 => PrivacyLevel::High,
        TrackInfoTag::Make
        | TrackInfoTag::Model
        | TrackInfoTag::Software
        | TrackInfoTag::CreateDate
        | TrackInfoTag::Author => PrivacyLevel::Medium,
        _ => PrivacyLevel::None,
    }
}

struct VideoMetadata {
    fields: Vec<ExifField>,
    width: Option<u32>,
    height: Option<u32>,
}

/// Reads metadata from a video file (MP4/MOV/M4V/3GP) via `nom-exif`, mapping it
/// into the same `ExifField` shape the rest of the app already knows how to
/// display and privacy-flag. Read-only for now — see `is_video_like`'s doc
/// comment for why removal isn't implemented yet.
fn read_video_metadata(path: &Path) -> VideoMetadata {
    use nom_exif::{EntryValue, MediaParser, MediaSource, TrackInfoTag};

    let mut result = VideoMetadata {
        fields: Vec::new(),
        width: None,
        height: None,
    };

    let Ok(source) = MediaSource::open(path) else {
        return result;
    };
    let mut parser = MediaParser::new();
    let Ok(track_info) = parser.parse_track(source) else {
        return result;
    };

    if let Some(EntryValue::U32(w)) = track_info.get(TrackInfoTag::Width) {
        result.width = Some(*w);
    }
    if let Some(EntryValue::U32(h)) = track_info.get(TrackInfoTag::Height) {
        result.height = Some(*h);
    }

    for (tag, value) in track_info.iter() {
        let privacy = video_privacy_level(tag);
        result.fields.push(ExifField {
            tag: video_tag_label(tag).to_string(),
            value: value.to_string(),
            privacy,
            is_gps: matches!(tag, TrackInfoTag::GpsIso6709),
        });
    }
    result
        .fields
        .sort_by(|a, b| b.privacy.cmp(&a.privacy).then(a.tag.cmp(&b.tag)));

    result
}

/// Turns a tag identifier like "GPSLatitude (primary)" into "GPS Latitude" for
/// display in the removed-fields summary: drops the scope suffix and splits
/// CamelCase/acronym boundaries into separate words.
fn humanize_tag_name(tag: &str) -> String {
    let base = tag.split(" (").next().unwrap_or(tag);
    let chars: Vec<char> = base.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if i > 0 && c.is_uppercase() {
            let prev = chars[i - 1];
            let next = chars.get(i + 1).copied();
            let boundary = prev.is_lowercase()
                || prev.is_numeric()
                || (prev.is_uppercase() && next.is_some_and(|n| n.is_lowercase()));
            if boundary {
                out.push(' ');
            }
        }
        out.push(c);
    }
    out
}

/// Reads metadata fields for whichever kind of file `path` is — photo (EXIF) or
/// video (via nom-exif). Used wherever we need "just give me the fields" without
/// caring about the video-only extras like width/height.
fn read_metadata_fields(path: &Path) -> Vec<ExifField> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if is_video_like(&ext) {
        read_video_metadata(path).fields
    } else {
        read_exif_fields(path)
    }
}

/// Diffs the fields present before cleaning against what's left in the cleaned
/// output file, returning human-readable names of everything privacy-sensitive
/// that got removed or changed.
///
/// Compares by (tag, value), not just tag presence: some fields can't be made
/// to fully disappear (MP4's `mvhd`/`tkhd` boxes always carry *some* creation
/// timestamp, since it's a mandatory structural field, not optional metadata —
/// ffmpeg zeroes it to the format's null/epoch value rather than removing it),
/// so a value that changed counts as removed too. Restricted to fields we
/// actually classify as privacy-sensitive, so incidental byte-level drift in
/// harmless fields (e.g. ffmpeg's remux rounding duration by a millisecond)
/// never shows up as something we claimed to strip for privacy.
fn compute_removed_summary(before: &[ExifField], dest: &Path) -> Vec<String> {
    let after = read_metadata_fields(dest);
    let after_values: std::collections::HashMap<&str, &str> =
        after.iter().map(|f| (f.tag.as_str(), f.value.as_str())).collect();
    before
        .iter()
        .filter(|f| f.privacy != PrivacyLevel::None)
        .filter(|f| after_values.get(f.tag.as_str()) != Some(&f.value.as_str()))
        .map(|f| humanize_tag_name(&f.tag))
        .collect()
}

fn load_entry(ctx: &egui::Context, path: PathBuf) -> ImageEntry {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_video = is_video_like(&ext);

    let mut entry = ImageEntry {
        path: path.clone(),
        texture: None,
        image_size: (0, 0),
        file_size: fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
        fields: Vec::new(),
        has_metadata: false,
        high_risk_count: 0,
        medium_risk_count: 0,
        has_gps: false,
        cleaned_to: None,
        removed_fields: Vec::new(),
        load_error: None,
        is_video,
    };

    if is_video {
        // No pixel preview for video — the `image` crate can't decode video
        // frames, and pulling in ffmpeg (or similar) just for a thumbnail would
        // mean requiring a separate install, unlike everything else this app does.
        let meta = read_video_metadata(&path);
        entry.fields = meta.fields;
        if let (Some(w), Some(h)) = (meta.width, meta.height) {
            entry.image_size = (w, h);
        }
    } else {
        match decode_for_preview(&path) {
            Ok(img) => {
                let rgba = img.to_rgba8();
                let (w, h) = (rgba.width(), rgba.height());
                entry.image_size = (w, h);

                let max_dim = 512u32;
                let preview = if w > max_dim || h > max_dim {
                    image::imageops::thumbnail(&rgba, max_dim, max_dim)
                } else {
                    rgba
                };
                let (pw, ph) = (preview.width(), preview.height());
                let color_image = egui::ColorImage::from_rgba_unmultiplied(
                    [pw as usize, ph as usize],
                    preview.as_raw(),
                );
                entry.texture = Some(ctx.load_texture(
                    path.display().to_string(),
                    color_image,
                    egui::TextureOptions::LINEAR,
                ));
            }
            Err(e) => {
                entry.load_error = Some(e);
            }
        }

        entry.fields = read_exif_fields(&path);
    }

    for f in &entry.fields {
        match f.privacy {
            PrivacyLevel::High => entry.high_risk_count += 1,
            PrivacyLevel::Medium => entry.medium_risk_count += 1,
            PrivacyLevel::None => {}
        }
        if f.is_gps {
            entry.has_gps = true;
        }
    }
    entry.has_metadata = !entry.fields.is_empty();

    entry
}

fn is_heic_like(ext: &str) -> bool {
    matches!(ext, "heic" | "heif" | "hif" | "avif")
}

const VIDEO_EXTENSIONS: &[&str] = &["mp4", "mov", "m4v", "3gp"];

/// Videos are view-only: `nom-exif` (pure Rust) reads their metadata fine, but
/// no pure-Rust crate can *write* MP4/MOV boxes back out, and the only robust
/// option (shelling out to ffmpeg) isn't preinstalled on any OS — unlike `sips`
/// for HEIC previews, it would mean requiring a separate install just for video.
fn is_video_like(ext: &str) -> bool {
    VIDEO_EXTENSIONS.contains(&ext)
}

/// The `image` crate can't decode HEIC/HEIF/AVIF, so for those we shell out
/// to macOS's built-in `sips` to get a PNG we *can* decode. This only works
/// on macOS; other platforms will still see EXIF data, just no preview.
fn decode_heic_via_sips(path: &Path) -> Result<image::DynamicImage, String> {
    // `NamedTempFile` creates the file atomically (O_EXCL) with a securely random
    // name, so `sips` always writes into a file we already own rather than a
    // path an attacker could pre-guess and symlink elsewhere.
    let tmp_file = tempfile::Builder::new()
        .prefix("ghostframe_preview_")
        .suffix(".png")
        .tempfile()
        .map_err(|e| format!("Could not create a temp file for HEIC preview: {e}"))?;
    let tmp_path = tmp_file.path();

    let path_str = path.to_str().ok_or("HEIC path is not valid UTF-8")?;
    let tmp_str = tmp_path.to_str().ok_or("temp path is not valid UTF-8")?;

    let output = std::process::Command::new("sips")
        .args(["-s", "format", "png", path_str, "--out", tmp_str])
        .output()
        .map_err(|e| format!("HEIC preview needs macOS's `sips` tool, which failed to run: {e}"))?;

    if !output.status.success() {
        return Err(format!(
            "Could not convert HEIC for preview: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    // `tmp_file` is dropped (and the file deleted) when this function returns.
    image::open(tmp_path).map_err(|e| e.to_string())
}

fn decode_for_preview(path: &Path) -> Result<image::DynamicImage, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if is_heic_like(&ext) {
        decode_heic_via_sips(path)
    } else {
        image::open(path).map_err(|e| format!("Could not decode image: {e}"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RemovalMode {
    /// Strip every metadata field, including harmless ones like color profile.
    All,
    /// Keep harmless fields, strip only what's flagged privacy-sensitive
    /// (GPS, camera/lens identifiers, serial numbers, timestamps, etc.).
    PrivacyOnly,
}

fn strip_file_metadata(source: &Path, dest: &Path, mode: RemovalMode) -> Result<(), String> {
    let ext = source
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if is_video_like(&ext) {
        return match mode {
            RemovalMode::All => strip_video_metadata_all(source, dest),
            RemovalMode::PrivacyOnly => strip_video_metadata_privacy_only(source, dest),
        };
    }

    match mode {
        RemovalMode::All => strip_all_metadata(source, dest),
        RemovalMode::PrivacyOnly => strip_privacy_sensitive_metadata(source, dest),
    }
}

fn unsupported_removal_message(ext: &str) -> String {
    format!(
        "Metadata removal isn't supported for .{ext} files (JPEG, PNG, WebP, TIFF and HEIC/HEIF/AVIF are supported)."
    )
}

/// Ghostframe doesn't bundle ffmpeg — unlike `sips` (used for HEIC previews),
/// it isn't preinstalled on any OS, so this is opt-in: video removal only works
/// if the user has separately installed it themselves. See the README for
/// install instructions.
///
/// A bare `Command::new("ffmpeg")` relies on the process's `PATH`, which is
/// fine when launched from a terminal but not when launched via Finder/Dock/
/// double-click: GUI apps on macOS don't go through a login shell, so they
/// never source `.zshrc`/`.bash_profile` and get a minimal PATH that excludes
/// Homebrew's `/opt/homebrew/bin` (Apple Silicon) or `/usr/local/bin` (Intel)
/// — so `ffmpeg` can be verified working in Terminal and still be invisible to
/// the running app. Falling back to the well-known install locations covers
/// that gap without requiring the user to do anything differently.
fn ffmpeg_candidates() -> &'static [&'static str] {
    &[
        "ffmpeg", // respects PATH — works as-is when launched from a terminal
        "/opt/homebrew/bin/ffmpeg", // Homebrew on Apple Silicon
        "/usr/local/bin/ffmpeg",    // Homebrew on Intel Macs, and common on Linux
        "/usr/bin/ffmpeg",          // common Linux distro package location
    ]
}

fn find_ffmpeg() -> Option<&'static str> {
    ffmpeg_candidates().iter().copied().find(|candidate| {
        std::process::Command::new(candidate)
            .arg("-version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    })
}

fn ffmpeg_available() -> bool {
    find_ffmpeg().is_some()
}

fn ffmpeg_missing_message() -> String {
    "Removing video metadata needs ffmpeg, which isn't installed (or isn't somewhere Ghostframe \
     checks). Ghostframe doesn't bundle it — see the README for a one-line install command, then \
     try again."
        .to_string()
}

fn run_ffmpeg(ffmpeg: &str, args: &[std::ffi::OsString]) -> Result<(), String> {
    let output = std::process::Command::new(ffmpeg)
        .args(args)
        .output()
        .map_err(|e| format!("Failed to run ffmpeg: {e}"))?;

    if !output.status.success() {
        return Err(format!(
            "ffmpeg failed to strip metadata: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

/// Strips every metadata field from a video losslessly (no re-encoding, `-c
/// copy`) by remuxing without carrying metadata or chapters forward.
fn strip_video_metadata_all(source: &Path, dest: &Path) -> Result<(), String> {
    let Some(ffmpeg) = find_ffmpeg() else {
        return Err(ffmpeg_missing_message());
    };

    let args: Vec<std::ffi::OsString> = vec![
        "-y".into(),
        "-i".into(),
        source.into(),
        "-map_metadata".into(),
        "-1".into(),
        "-map_chapters".into(),
        "-1".into(),
        "-c".into(),
        "copy".into(),
        dest.into(),
    ];
    run_ffmpeg(ffmpeg, &args)
}

/// Metadata keys known to carry GPS location, device identity, or timestamps in
/// MP4/MOV files — covers Apple's `com.apple.quicktime.*` convention (verified
/// against a real AVFoundation-encoded file) plus the generic key names Android
/// and other software commonly use. Not necessarily exhaustive across every
/// device/software's export convention, unlike the "All metadata" mode which
/// strips everything regardless of naming.
const VIDEO_PRIVACY_SENSITIVE_KEYS: &[&str] = &[
    "com.apple.quicktime.location.ISO6709",
    "com.apple.quicktime.make",
    "com.apple.quicktime.model",
    "com.apple.quicktime.software",
    "com.apple.quicktime.creationdate",
    "com.apple.quicktime.author",
    "location",
    "location-eng",
    "make",
    "model",
    "creation_time",
    "author",
    "artist",
];

/// Keeps harmless fields (codec info, dimensions, etc.) but clears the specific
/// metadata keys known to be privacy-sensitive, via ffmpeg's `-metadata` clear
/// syntax (`key=` with no value removes it) rather than dropping everything.
fn strip_video_metadata_privacy_only(source: &Path, dest: &Path) -> Result<(), String> {
    let Some(ffmpeg) = find_ffmpeg() else {
        return Err(ffmpeg_missing_message());
    };

    let mut args: Vec<std::ffi::OsString> = vec!["-y".into(), "-i".into(), source.into()];
    for key in VIDEO_PRIVACY_SENSITIVE_KEYS {
        args.push("-metadata:g".into());
        args.push(format!("{key}=").into());
    }
    // creation_time is commonly duplicated at the stream level, not just globally.
    args.push("-metadata:s:v:0".into());
    args.push("creation_time=".into());
    args.push("-c".into());
    args.push("copy".into());
    args.push(dest.into());

    run_ffmpeg(ffmpeg, &args)
}

fn strip_all_metadata(source: &Path, dest: &Path) -> Result<(), String> {
    let ext = source
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if is_heic_like(&ext) || ext == "tiff" || ext == "tif" {
        fs::copy(source, dest).map_err(|e| e.to_string())?;
        little_exif::metadata::Metadata::file_clear_metadata(dest).map_err(|e| e.to_string())?;
        return Ok(());
    }

    let bytes = fs::read(source).map_err(|e| e.to_string())?;

    match ext.as_str() {
        "jpg" | "jpeg" => {
            use img_parts::jpeg::Jpeg;
            use img_parts::{Bytes, ImageEXIF, ImageICC};
            let mut jpeg = Jpeg::from_bytes(Bytes::from(bytes)).map_err(|e| e.to_string())?;
            jpeg.set_exif(None);
            jpeg.set_icc_profile(None);
            let out = fs::File::create(dest).map_err(|e| e.to_string())?;
            jpeg.encoder().write_to(out).map_err(|e| e.to_string())?;
            Ok(())
        }
        "png" => {
            use img_parts::png::Png;
            use img_parts::{Bytes, ImageEXIF, ImageICC};
            let mut png = Png::from_bytes(Bytes::from(bytes)).map_err(|e| e.to_string())?;
            png.set_exif(None);
            png.set_icc_profile(None);
            let out = fs::File::create(dest).map_err(|e| e.to_string())?;
            png.encoder().write_to(out).map_err(|e| e.to_string())?;
            Ok(())
        }
        "webp" => {
            use img_parts::webp::WebP;
            use img_parts::{Bytes, ImageEXIF};
            let mut webp = WebP::from_bytes(Bytes::from(bytes)).map_err(|e| e.to_string())?;
            webp.set_exif(None);
            let out = fs::File::create(dest).map_err(|e| e.to_string())?;
            webp.encoder().write_to(out).map_err(|e| e.to_string())?;
            Ok(())
        }
        other => Err(unsupported_removal_message(other)),
    }
}

/// All standard GPS IFD tag numbers (lat/long/altitude/timestamp/etc.), plus the
/// IFD0 pointer tag that links to the GPS IFD in the first place.
const GPS_TAG_HEXES: std::ops::RangeInclusive<u16> = 0x0000..=0x001f;
const GPS_INFO_HEX: u16 = 0x8825;

/// (tag number, IFD group) pairs for every non-GPS tag `privacy_level_for` flags
/// as High or Medium risk — kept in sync with that function by hand, since
/// little_exif's tag enum and kamadak-exif's don't share a common type.
const PRIVACY_SENSITIVE_HEXES: &[(u16, little_exif::ifd::ExifTagGroup)] = &[
    (0x010f, little_exif::ifd::ExifTagGroup::GENERIC), // Make
    (0x0110, little_exif::ifd::ExifTagGroup::GENERIC), // Model
    (0x0131, little_exif::ifd::ExifTagGroup::GENERIC), // Software
    (0x013b, little_exif::ifd::ExifTagGroup::GENERIC), // Artist
    (0x9003, little_exif::ifd::ExifTagGroup::EXIF),    // DateTimeOriginal
    (0x9004, little_exif::ifd::ExifTagGroup::EXIF),    // DateTimeDigitized
    (0x9286, little_exif::ifd::ExifTagGroup::EXIF),    // UserComment
    (0xa420, little_exif::ifd::ExifTagGroup::EXIF),    // ImageUniqueID
    (0xa430, little_exif::ifd::ExifTagGroup::EXIF),    // CameraOwnerName
    (0xa431, little_exif::ifd::ExifTagGroup::EXIF),    // BodySerialNumber
    (0xa433, little_exif::ifd::ExifTagGroup::EXIF),    // LensMake
    (0xa434, little_exif::ifd::ExifTagGroup::EXIF),    // LensModel
    (0xa435, little_exif::ifd::ExifTagGroup::EXIF),    // LensSerialNumber
];

fn strip_privacy_sensitive_metadata(source: &Path, dest: &Path) -> Result<(), String> {
    let ext = source
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let supported =
        matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "tiff" | "tif") || is_heic_like(&ext);
    if !supported {
        return Err(unsupported_removal_message(&ext));
    }

    fs::copy(source, dest).map_err(|e| e.to_string())?;

    let mut metadata =
        little_exif::metadata::Metadata::new_from_path(dest).map_err(|e| e.to_string())?;
    for hex in GPS_TAG_HEXES {
        metadata.remove_tag_by_hex_group(hex, little_exif::ifd::ExifTagGroup::GPS);
    }
    metadata.remove_tag_by_hex_group(GPS_INFO_HEX, little_exif::ifd::ExifTagGroup::GENERIC);
    for &(hex, group) in PRIVACY_SENSITIVE_HEXES {
        metadata.remove_tag_by_hex_group(hex, group);
    }
    metadata.write_to_file(dest).map_err(|e| e.to_string())?;

    Ok(())
}

fn default_clean_path(source: &Path) -> PathBuf {
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("image");
    let ext = source.extension().and_then(|e| e.to_str()).unwrap_or("jpg");
    let mut name = format!("{stem}_clean.{ext}");
    let mut candidate = source.with_file_name(&name);
    let mut n = 2;
    while candidate.exists() {
        name = format!("{stem}_clean_{n}.{ext}");
        candidate = source.with_file_name(&name);
        n += 1;
    }
    candidate
}

const IMAGE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "gif", "bmp", "tiff", "tif", "heic", "heif", "avif",
];

/// All extensions the "Add Media…" dialog and folder drag & drop will pick up,
/// photos and videos alike.
fn all_supported_extensions() -> Vec<&'static str> {
    IMAGE_EXTENSIONS
        .iter()
        .chain(VIDEO_EXTENSIONS.iter())
        .copied()
        .collect()
}

/// Caps how many files a single dropped folder can contribute, so accidentally
/// dragging in something huge (an entire Pictures library) doesn't hang the UI —
/// `load_entry` decodes and generates a preview texture for each one synchronously.
const MAX_FILES_PER_FOLDER: usize = 500;

/// Expands any dropped/selected directories into the image/video files inside
/// them (recursively), leaving plain file paths untouched. Individual files
/// picked via the file dialog are never directories, so this is a no-op there.
fn expand_paths(paths: Vec<PathBuf>) -> (Vec<PathBuf>, bool) {
    let mut result = Vec::new();
    let mut truncated = false;
    let supported = all_supported_extensions();

    for path in paths {
        if path.is_dir() {
            let mut found: Vec<PathBuf> = walkdir::WalkDir::new(&path)
                .into_iter()
                .filter_map(|e| e.ok())
                .filter(|e| e.file_type().is_file())
                .filter(|e| {
                    e.path()
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .map(|ext| supported.contains(&ext.to_ascii_lowercase().as_str()))
                        .unwrap_or(false)
                })
                .map(|e| e.path().to_path_buf())
                .collect();
            found.sort();
            if result.len() + found.len() > MAX_FILES_PER_FOLDER {
                let remaining = MAX_FILES_PER_FOLDER.saturating_sub(result.len());
                found.truncate(remaining);
                truncated = true;
            }
            result.extend(found);
        } else {
            result.push(path);
        }
    }

    (result, truncated)
}

/// macOS's blocking `NSOpenPanel` (`rfd::FileDialog`, via `runModal`) nests a nested
/// AppKit run loop inside winit's event handling. Certain interactions inside that
/// panel (e.g. deleting a file, which fires extra AppKit notifications) can trigger
/// another event dispatch while winit's reentrancy guard is still held, which aborts
/// the whole process ("tried to handle event while another event is currently being
/// handled"). `rfd::AsyncFileDialog` instead uses a non-blocking sheet
/// (`beginSheetModalForWindow:completionHandler:`), so we drive it to completion on a
/// background thread and hand the result back through a channel polled each frame.
///
/// This reentrancy guard is specific to winit's macOS/AppKit backend, so the
/// workaround is scoped to macOS only. On Linux, `rfd`'s async path goes through the
/// XDG desktop portal over D-Bus, which can hang indefinitely in some desktop
/// environments (missing/misconfigured portal daemon) and never wake the background
/// thread — leaving `pending_dialog` stuck forever and every dialog button disabled.
/// Linux and Windows never had the reentrancy problem in the first place, so they
/// just use the plain blocking dialog directly; the result is already in the channel
/// by the time the caller gets it back, so `poll_pending_dialog` resolves it on the
/// very next frame with no behavior change from the caller's point of view.
#[cfg(target_os = "macos")]
fn spawn_pick_files() -> mpsc::Receiver<Option<Vec<PathBuf>>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let result = pollster::block_on(
            rfd::AsyncFileDialog::new()
                .add_filter("Images & Videos", &all_supported_extensions())
                .pick_files(),
        );
        let paths = result.map(|handles| handles.into_iter().map(|h| h.path().to_path_buf()).collect());
        let _ = tx.send(paths);
    });
    rx
}

#[cfg(target_os = "macos")]
fn spawn_save_file(dir: PathBuf, file_name: String) -> mpsc::Receiver<Option<PathBuf>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let result = pollster::block_on(
            rfd::AsyncFileDialog::new()
                .set_directory(&dir)
                .set_file_name(&file_name)
                .save_file(),
        );
        let _ = tx.send(result.map(|h| h.path().to_path_buf()));
    });
    rx
}

#[cfg(target_os = "macos")]
fn spawn_pick_folder(title: &'static str) -> mpsc::Receiver<Option<PathBuf>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let result = pollster::block_on(rfd::AsyncFileDialog::new().set_title(title).pick_folder());
        let _ = tx.send(result.map(|h| h.path().to_path_buf()));
    });
    rx
}

#[cfg(not(target_os = "macos"))]
fn spawn_pick_files() -> mpsc::Receiver<Option<Vec<PathBuf>>> {
    let (tx, rx) = mpsc::channel();
    let result = rfd::FileDialog::new()
        .add_filter("Images & Videos", &all_supported_extensions())
        .pick_files();
    let _ = tx.send(result);
    rx
}

#[cfg(not(target_os = "macos"))]
fn spawn_save_file(dir: PathBuf, file_name: String) -> mpsc::Receiver<Option<PathBuf>> {
    let (tx, rx) = mpsc::channel();
    let result = rfd::FileDialog::new()
        .set_directory(&dir)
        .set_file_name(&file_name)
        .save_file();
    let _ = tx.send(result);
    rx
}

#[cfg(not(target_os = "macos"))]
fn spawn_pick_folder(title: &'static str) -> mpsc::Receiver<Option<PathBuf>> {
    let (tx, rx) = mpsc::channel();
    let result = rfd::FileDialog::new().set_title(title).pick_folder();
    let _ = tx.send(result);
    rx
}

enum PendingDialog {
    AddImages(mpsc::Receiver<Option<Vec<PathBuf>>>),
    RemoveSelected {
        idx: usize,
        source: PathBuf,
        rx: mpsc::Receiver<Option<PathBuf>>,
    },
    RemoveAll(mpsc::Receiver<Option<PathBuf>>),
}

/// A tiny on-disk preference file so "check for updates" stays opted in (or out)
/// across launches without needing a full settings/persistence framework. Nothing
/// in here is sensitive — just a single boolean.
mod update_check {
    use super::*;
    use std::time::Duration;

    #[derive(serde::Serialize, serde::Deserialize, Default)]
    pub struct Config {
        pub check_for_updates: bool,
    }

    fn config_path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("Ghostframe").join("config.json"))
    }

    pub fn load_config() -> Config {
        config_path()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_config(config: &Config) {
        let Some(path) = config_path() else { return };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(config) {
            let _ = fs::write(path, json);
        }
    }

    #[derive(serde::Deserialize)]
    pub(crate) struct GithubRelease {
        pub(crate) tag_name: String,
        pub(crate) assets: Vec<GithubAsset>,
    }

    #[derive(serde::Deserialize)]
    pub(crate) struct GithubAsset {
        pub(crate) name: String,
        pub(crate) browser_download_url: String,
    }

    pub struct UpdateInfo {
        pub version: String,
        pub download_url: String,
        pub asset_name: String,
    }

    #[cfg(target_os = "macos")]
    pub(crate) const ASSET_NAME: &str = "Ghostframe-macos.zip";
    #[cfg(target_os = "windows")]
    pub(crate) const ASSET_NAME: &str = "Ghostframe-windows.zip";
    #[cfg(all(unix, not(target_os = "macos")))]
    pub(crate) const ASSET_NAME: &str = "ghostframe-linux-x86_64.tar.gz";

    const USER_AGENT: &str = "ghostframe-update-check";
    const RELEASES_URL: &str =
        "https://api.github.com/repos/smowggyayy/ghostframe/releases/latest";

    /// Only ever called when the user has opted in via the "Check for updates"
    /// checkbox — nothing here runs on a fresh install or with it left unchecked.
    pub fn spawn_check() -> mpsc::Receiver<Option<UpdateInfo>> {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(check());
        });
        rx
    }

    fn agent(timeout: Duration) -> ureq::Agent {
        ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .build()
            .into()
    }

    /// Pure decision logic, kept separate from the network call so it's testable
    /// without hitting GitHub: given a release and the version we're currently
    /// running, decide whether it's actually newer and find the right asset.
    pub(crate) fn decide_update(
        release: &GithubRelease,
        current_version: &str,
        asset_name: &str,
    ) -> Option<UpdateInfo> {
        let latest = semver::Version::parse(release.tag_name.trim_start_matches('v')).ok()?;
        let current = semver::Version::parse(current_version).ok()?;
        if latest <= current {
            return None;
        }

        let asset = release.assets.iter().find(|a| a.name == asset_name)?;
        Some(UpdateInfo {
            version: release.tag_name.clone(),
            download_url: asset.browser_download_url.clone(),
            asset_name: asset.name.clone(),
        })
    }

    fn check() -> Option<UpdateInfo> {
        let release: GithubRelease = agent(Duration::from_secs(10))
            .get(RELEASES_URL)
            .header("User-Agent", USER_AGENT)
            .header("Accept", "application/vnd.github+json")
            .call()
            .ok()?
            .body_mut()
            .read_json()
            .ok()?;

        decide_update(&release, env!("CARGO_PKG_VERSION"), ASSET_NAME)
    }

    /// Downloads the release asset to the user's Downloads folder — this is a
    /// separate, explicit click from the "Check for updates" opt-in, since
    /// finding out a version exists and actually pulling a multi-MB binary down
    /// are different levels of consent.
    pub fn spawn_download(url: String, asset_name: String) -> mpsc::Receiver<Result<PathBuf, String>> {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(download(&url, &asset_name));
        });
        rx
    }

    fn download(url: &str, asset_name: &str) -> Result<PathBuf, String> {
        let mut response = agent(Duration::from_secs(120))
            .get(url)
            .header("User-Agent", USER_AGENT)
            .call()
            .map_err(|e| e.to_string())?;

        let dest_dir = dirs::download_dir().ok_or("Could not find your Downloads folder")?;
        fs::create_dir_all(&dest_dir).map_err(|e| e.to_string())?;
        let dest_path = dest_dir.join(asset_name);

        let mut file = fs::File::create(&dest_path).map_err(|e| e.to_string())?;
        std::io::copy(&mut response.body_mut().as_reader(), &mut file).map_err(|e| e.to_string())?;

        Ok(dest_path)
    }

    /// Reveals the downloaded file in the OS file manager so the user can finish
    /// installing it the normal way (unzip, drag to Applications, etc.).
    pub fn reveal_in_file_manager(path: &Path) {
        #[cfg(target_os = "macos")]
        {
            let _ = std::process::Command::new("open").arg("-R").arg(path).spawn();
        }
        #[cfg(target_os = "windows")]
        {
            let mut arg = std::ffi::OsString::from("/select,");
            arg.push(path.as_os_str());
            let _ = std::process::Command::new("explorer").arg(arg).spawn();
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            if let Some(parent) = path.parent() {
                let _ = std::process::Command::new("xdg-open").arg(parent).spawn();
            }
        }
    }
}

struct AppState {
    images: Vec<ImageEntry>,
    selected: Option<usize>,
    status: String,
    pending_dialog: Option<PendingDialog>,
    removal_mode: RemovalMode,
    check_for_updates: bool,
    update_check: Option<mpsc::Receiver<Option<update_check::UpdateInfo>>>,
    available_update: Option<update_check::UpdateInfo>,
    update_dismissed: bool,
    update_download: Option<mpsc::Receiver<Result<PathBuf, String>>>,
    update_download_status: Option<String>,
    /// Checked once at startup rather than on every frame — it's a subprocess
    /// spawn, and ffmpeg being installed or not doesn't change while we're running.
    ffmpeg_available: bool,
}

impl Default for AppState {
    fn default() -> Self {
        let config = update_check::load_config();
        let update_check = if config.check_for_updates {
            Some(update_check::spawn_check())
        } else {
            None
        };

        Self {
            images: Vec::new(),
            selected: None,
            status: "Open or drop one or more photos or videos to inspect their metadata."
                .to_string(),
            pending_dialog: None,
            removal_mode: RemovalMode::All,
            check_for_updates: config.check_for_updates,
            update_check,
            available_update: None,
            update_dismissed: false,
            update_download: None,
            update_download_status: None,
            ffmpeg_available: ffmpeg_available(),
        }
    }
}

impl AppState {
    fn add_paths(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        let (paths, truncated) = expand_paths(paths);
        if paths.is_empty() {
            return;
        }
        let mut added = 0;
        for path in paths {
            self.images.push(load_entry(ctx, path));
            added += 1;
        }
        self.selected = Some(self.images.len() - 1);
        self.status = if truncated {
            format!(
                "Loaded {added} image(s). {} total. A dropped folder had more than {MAX_FILES_PER_FOLDER} images, so the rest were skipped.",
                self.images.len()
            )
        } else {
            format!("Loaded {added} image(s). {} total.", self.images.len())
        };
    }

    fn strip_all_to_dir(&mut self, out_dir: PathBuf) {
        let mode = self.removal_mode;
        let ffmpeg_ready = self.ffmpeg_available;
        let mut ok = 0;
        let mut failed = 0;
        let mut gps_removed = 0;
        let mut videos_skipped = 0;
        for entry in &mut self.images {
            if entry.is_video && !ffmpeg_ready {
                // Skip proactively rather than attempting and failing per-file —
                // "ffmpeg isn't installed" is a one-time system fact, not a
                // per-video error, so don't inflate the "failed" count with it.
                videos_skipped += 1;
                continue;
            }

            let mut dest = out_dir.join(entry.file_name());
            // Avoid clobbering an existing file in the destination folder.
            let mut n = 2;
            let stem = entry
                .path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("image")
                .to_string();
            let ext = entry
                .path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("jpg")
                .to_string();
            while dest.exists() {
                dest = out_dir.join(format!("{stem}_{n}.{ext}"));
                n += 1;
            }

            match strip_file_metadata(&entry.path, &dest, mode) {
                Ok(()) => {
                    let removed = compute_removed_summary(&entry.fields, &dest);
                    if entry.has_gps && removed.iter().any(|r| r.starts_with("GPS")) {
                        gps_removed += 1;
                    }
                    entry.removed_fields = removed;
                    entry.cleaned_to = Some(dest);
                    ok += 1;
                }
                Err(_) => failed += 1,
            }
        }

        let skipped_note = if videos_skipped > 0 {
            format!(" ({videos_skipped} video(s) skipped — install ffmpeg to remove video metadata)")
        } else {
            String::new()
        };

        self.status = if failed == 0 {
            format!(
                "Removed metadata from {ok} image(s) — including GPS location from {gps_removed} of them{skipped_note} — saved to {}",
                out_dir.display()
            )
        } else {
            format!(
                "Removed metadata from {ok} image(s) — including GPS location from {gps_removed} of them{skipped_note}; \
                 {failed} failed (unsupported format?) — saved to {}",
                out_dir.display()
            )
        };
    }

    /// Polls any in-flight file dialog. Dialogs run on a background thread (see
    /// `spawn_pick_files` etc.), so this just checks whether the result has arrived yet.
    fn poll_pending_dialog(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_dialog.take() else {
            return;
        };

        match pending {
            PendingDialog::AddImages(rx) => match rx.try_recv() {
                Ok(Some(paths)) => self.add_paths(ctx, paths),
                Ok(None) => self.status = "No images selected.".to_string(),
                Err(mpsc::TryRecvError::Empty) => {
                    self.pending_dialog = Some(PendingDialog::AddImages(rx));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status = "File dialog closed unexpectedly.".to_string();
                }
            },
            PendingDialog::RemoveSelected { idx, source, rx } => match rx.try_recv() {
                Ok(Some(dest)) => match strip_file_metadata(&source, &dest, self.removal_mode) {
                    Ok(()) => {
                        let removed = self
                            .images
                            .get(idx)
                            .map(|entry| compute_removed_summary(&entry.fields, &dest))
                            .unwrap_or_default();
                        self.status = if removed.is_empty() {
                            format!("Saved metadata-free copy to {}", dest.display())
                        } else {
                            format!(
                                "Removed {} field(s) ({}) — saved to {}",
                                removed.len(),
                                removed.join(", "),
                                dest.display()
                            )
                        };
                        if let Some(entry) = self.images.get_mut(idx) {
                            entry.cleaned_to = Some(dest);
                            entry.removed_fields = removed;
                        }
                    }
                    Err(e) => self.status = format!("Failed to remove metadata: {e}"),
                },
                Ok(None) => self.status = "Cancelled.".to_string(),
                Err(mpsc::TryRecvError::Empty) => {
                    self.pending_dialog = Some(PendingDialog::RemoveSelected { idx, source, rx });
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status = "File dialog closed unexpectedly.".to_string();
                }
            },
            PendingDialog::RemoveAll(rx) => match rx.try_recv() {
                Ok(Some(out_dir)) => self.strip_all_to_dir(out_dir),
                Ok(None) => self.status = "Cancelled.".to_string(),
                Err(mpsc::TryRecvError::Empty) => {
                    self.pending_dialog = Some(PendingDialog::RemoveAll(rx));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status = "File dialog closed unexpectedly.".to_string();
                }
            },
        }

        // Keep polling promptly every frame while a dialog is still in flight.
        if self.pending_dialog.is_some() {
            ctx.request_repaint();
        }
    }

    /// Sets "check for updates" on or off and persists it. Turning it on kicks off
    /// an immediate check; turning it off drops any update info already shown, so
    /// the checkbox state always matches what's actually happened.
    fn set_check_for_updates(&mut self, enabled: bool) {
        self.check_for_updates = enabled;
        update_check::save_config(&update_check::Config {
            check_for_updates: enabled,
        });
        if enabled {
            self.update_check = Some(update_check::spawn_check());
        } else {
            self.update_check = None;
            self.available_update = None;
            self.update_dismissed = false;
        }
    }

    fn poll_update_check(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.update_check {
            match rx.try_recv() {
                Ok(info) => {
                    self.available_update = info;
                    self.update_check = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.update_check = None;
                }
            }
        }

        if let Some(rx) = &self.update_download {
            match rx.try_recv() {
                Ok(Ok(path)) => {
                    update_check::reveal_in_file_manager(&path);
                    self.update_download_status = Some(format!("Downloaded to {}", path.display()));
                    self.update_download = None;
                }
                Ok(Err(e)) => {
                    self.update_download_status = Some(format!("Download failed: {e}"));
                    self.update_download = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.update_download = None;
                }
            }
        }
    }
}

impl eframe::App for AppState {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_pending_dialog(ctx);
        self.poll_update_check(ctx);

        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !dropped.is_empty() {
            self.add_paths(ctx, dropped);
        }

        egui::TopBottomPanel::top("toolbar")
            .frame(
                egui::Frame::default()
                    .fill(theme::PANEL)
                    .inner_margin(Margin::symmetric(16.0, 12.0))
                    .stroke(Stroke::new(1.0_f32, theme::STROKE)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("👻 Ghostframe").size(19.0).strong().color(theme::TEXT));
                    ui.add_space(16.0);

                    let dialog_busy = self.pending_dialog.is_some();

                    if colored_button(ui, "📂  Add Media…", theme::ACCENT, !dialog_busy).clicked() {
                        self.pending_dialog = Some(PendingDialog::AddImages(spawn_pick_files()));
                        self.status = "Waiting for file dialog…".to_string();
                    }

                    let selected_is_video = self
                        .selected
                        .and_then(|idx| self.images.get(idx))
                        .is_some_and(|entry| entry.is_video);
                    let selected_needs_ffmpeg = selected_is_video && !self.ffmpeg_available;
                    let has_selection = self.selected.is_some();
                    let remove_selected_response = colored_button(
                        ui,
                        "🗑  Remove Metadata (Selected)…",
                        theme::WARNING,
                        has_selection && !dialog_busy,
                    );
                    let remove_selected_response = if selected_needs_ffmpeg {
                        remove_selected_response.on_hover_text(
                            "This video's metadata can't be removed without ffmpeg installed — see the README.",
                        )
                    } else {
                        remove_selected_response
                    };
                    if remove_selected_response.clicked() {
                        if let Some(idx) = self.selected {
                            let source = self.images[idx].path.clone();
                            let dir = source
                                .parent()
                                .unwrap_or(Path::new("."))
                                .to_path_buf();
                            let file_name = default_clean_path(&source)
                                .file_name()
                                .unwrap()
                                .to_string_lossy()
                                .to_string();
                            let rx = spawn_save_file(dir, file_name);
                            self.pending_dialog = Some(PendingDialog::RemoveSelected { idx, source, rx });
                            self.status = "Waiting for file dialog…".to_string();
                        }
                    }

                    let has_images = !self.images.is_empty();
                    if colored_button(
                        ui,
                        &format!("🗑  Remove Metadata (All {})…", self.images.len()),
                        theme::DANGER,
                        has_images && !dialog_busy,
                    )
                    .clicked()
                    {
                        let rx = spawn_pick_folder("Choose a folder to save metadata-free copies");
                        self.pending_dialog = Some(PendingDialog::RemoveAll(rx));
                        self.status = "Waiting for file dialog…".to_string();
                    }

                    if ui
                        .add_enabled(has_images, egui::Button::new("Clear List").rounding(Rounding::same(8.0)))
                        .clicked()
                    {
                        self.images.clear();
                        self.selected = None;
                        self.status = "Cleared.".to_string();
                    }
                });

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Remove:").color(theme::TEXT_MUTED).small());
                    if ui
                        .selectable_label(self.removal_mode == RemovalMode::All, "All metadata")
                        .on_hover_text("Strips everything, including harmless fields like color profile.")
                        .clicked()
                    {
                        self.removal_mode = RemovalMode::All;
                    }
                    if ui
                        .selectable_label(
                            self.removal_mode == RemovalMode::PrivacyOnly,
                            "Privacy-sensitive only",
                        )
                        .on_hover_text(
                            "Keeps harmless fields (color profile, resolution) but strips GPS location, \
                             camera/lens identifiers, serial numbers, and timestamps.",
                        )
                        .clicked()
                    {
                        self.removal_mode = RemovalMode::PrivacyOnly;
                    }

                    ui.add_space(16.0);
                    let mut check_for_updates = self.check_for_updates;
                    if ui
                        .checkbox(&mut check_for_updates, "Check for updates")
                        .on_hover_text(
                            "When checked, Ghostframe asks GitHub on startup whether a newer version \
                             exists. Left unchecked (the default), it never makes any network request.",
                        )
                        .changed()
                    {
                        self.set_check_for_updates(check_for_updates);
                    }
                });
            });

        if let Some(info) = &self.available_update {
            if !self.update_dismissed {
                let version = info.version.clone();
                let download_url = info.download_url.clone();
                let asset_name = info.asset_name.clone();
                let downloading = self.update_download.is_some();

                egui::TopBottomPanel::top("update_banner")
                    .frame(
                        egui::Frame::default()
                            .fill(theme::ACCENT.gamma_multiply(0.22))
                            .inner_margin(Margin::symmetric(16.0, 10.0))
                            .stroke(Stroke::new(1.0_f32, theme::ACCENT)),
                    )
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("🎉 Ghostframe {version} is available."))
                                    .color(theme::TEXT)
                                    .strong(),
                            );
                            if let Some(status) = &self.update_download_status {
                                ui.label(RichText::new(status).color(theme::TEXT_MUTED).small());
                            }
                            if colored_button(ui, "Download Update", theme::ACCENT, !downloading)
                                .clicked()
                            {
                                self.update_download_status =
                                    Some("Downloading…".to_string());
                                self.update_download =
                                    Some(update_check::spawn_download(download_url, asset_name));
                            }
                            if ui
                                .small_button("X")
                                .on_hover_text("Dismiss")
                                .clicked()
                            {
                                self.update_dismissed = true;
                            }
                        });
                    });
            }
        }

        egui::TopBottomPanel::bottom("status")
            .frame(
                egui::Frame::default()
                    .fill(theme::PANEL)
                    .inner_margin(Margin::symmetric(16.0, 8.0))
                    .stroke(Stroke::new(1.0_f32, theme::STROKE)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    // Reserve the version's space from the right edge first, then let
                    // the status message truncate into whatever's left — otherwise a
                    // long status (e.g. a long save path) would push the version off
                    // the edge instead of the other way around.
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                                .color(theme::TEXT_MUTED)
                                .small(),
                        );
                        ui.add(
                            egui::Label::new(RichText::new(&self.status).color(theme::TEXT_MUTED))
                                .truncate(),
                        )
                        .on_hover_text(&self.status);
                    });
                });
            });

        egui::SidePanel::left("list")
            .resizable(true)
            .default_width(270.0)
            .frame(
                egui::Frame::default()
                    .fill(theme::BG)
                    .inner_margin(Margin::symmetric(12.0, 14.0))
                    .stroke(Stroke::new(1.0_f32, theme::STROKE)),
            )
            .show(ctx, |ui| {
                ui.label(RichText::new("IMAGES").size(12.0).strong().color(theme::TEXT_MUTED));
                ui.add_space(8.0);
                if self.images.is_empty() {
                    ui.label(
                        RichText::new("Drag & drop photos or videos here, or click Add Media.")
                            .color(theme::TEXT_MUTED),
                    );
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let mut clicked_idx = None;
                    let ffmpeg_available = self.ffmpeg_available;
                    for (idx, entry) in self.images.iter().enumerate() {
                        let selected = self.selected == Some(idx);

                        let frame = egui::Frame::default()
                            .fill(if selected {
                                theme::ACCENT.gamma_multiply(0.35)
                            } else {
                                theme::PANEL
                            })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if selected { theme::ACCENT } else { theme::STROKE },
                            ))
                            .rounding(Rounding::same(8.0))
                            .inner_margin(Margin::symmetric(10.0, 8.0));

                        let row = frame.show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                if entry.is_video {
                                    let hover = if ffmpeg_available {
                                        "Video — metadata removal via ffmpeg"
                                    } else {
                                        "Video — install ffmpeg to remove its metadata (view only otherwise)"
                                    };
                                    ui.label(
                                        RichText::new("🎬")
                                            .color(theme::TEXT_MUTED)
                                            .small(),
                                    )
                                    .on_hover_text(hover);
                                }
                                if entry.has_gps {
                                    ui.label(RichText::new("📍").color(theme::DANGER));
                                }
                                ui.label(RichText::new(entry.file_name()).color(theme::TEXT));
                                if entry.cleaned_to.is_some() {
                                    ui.label(RichText::new("✔").color(theme::SUCCESS));
                                }
                            });
                            if entry.high_risk_count > 0 {
                                ui.label(
                                    RichText::new(format!(
                                        "⚠ {} privacy-sensitive field(s)",
                                        entry.high_risk_count
                                    ))
                                    .color(theme::WARNING)
                                    .small(),
                                );
                            }
                        });

                        let response = ui.interact(
                            row.response.rect,
                            ui.id().with(("image_row", idx)),
                            egui::Sense::click(),
                        );
                        if response.clicked() {
                            clicked_idx = Some(idx);
                        }
                        if response.hovered() && !selected {
                            ui.painter().rect_stroke(
                                row.response.rect,
                                Rounding::same(8.0),
                                Stroke::new(1.0_f32, theme::ACCENT.gamma_multiply(0.6)),
                            );
                        }

                        ui.add_space(6.0);
                    }
                    if let Some(idx) = clicked_idx {
                        self.selected = Some(idx);
                    }
                });
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::default().fill(theme::BG).inner_margin(Margin::same(18.0)))
            .show(ctx, |ui| {
                let Some(idx) = self.selected else {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new("Select an image on the left to view its metadata.")
                                .color(theme::TEXT_MUTED),
                        );
                    });
                    return;
                };
                let entry = &self.images[idx];

                // One scroll area for the whole panel body — otherwise content that
                // overflows a short window (like the removed-fields card below) has
                // no way to be reached, since it sits outside the metadata grid's
                // own inner scroll region.
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        egui::Frame::default()
                            .fill(theme::PANEL)
                            .stroke(Stroke::new(1.0_f32, theme::STROKE))
                            .rounding(Rounding::same(10.0))
                            .inner_margin(Margin::same(14.0))
                            .show(ui, |ui| {
                                ui.set_width(300.0);
                                // Frame content otherwise inherits the parent's layout direction
                                // (LeftToRight, from the outer horizontal_top) — force vertical
                                // stacking explicitly so these rows don't overlap.
                                ui.vertical(|ui| {
                                    ui.label(RichText::new("PREVIEW").size(12.0).strong().color(theme::TEXT_MUTED));
                                    ui.add_space(6.0);
                                    if let Some(texture) = &entry.texture {
                                        let avail = 272.0f32;
                                        let size = texture.size_vec2();
                                        let scale = (avail / size.x).min(1.0);
                                        ui.add(egui::Image::new(texture).fit_to_exact_size(size * scale).rounding(Rounding::same(6.0)));
                                    } else if entry.is_video {
                                        egui::Frame::default()
                                            .fill(theme::PANEL_ALT)
                                            .rounding(Rounding::same(6.0))
                                            .inner_margin(Margin::same(12.0))
                                            .show(ui, |ui| {
                                                ui.set_width(272.0 - 24.0);
                                                ui.vertical_centered(|ui| {
                                                    ui.add_space(24.0);
                                                    ui.label(RichText::new("🎬").size(32.0));
                                                    ui.add_space(6.0);
                                                    ui.label(
                                                        RichText::new("No preview for video files")
                                                            .color(theme::TEXT_MUTED)
                                                            .small(),
                                                    );
                                                    ui.add_space(24.0);
                                                });
                                            });
                                    } else if let Some(err) = &entry.load_error {
                                        ui.colored_label(theme::DANGER, err);
                                    }
                                    ui.add_space(8.0);
                                    ui.separator();
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(format!(
                                            "Dimensions: {} x {}",
                                            entry.image_size.0, entry.image_size.1
                                        ))
                                        .color(theme::TEXT_MUTED),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!("File: {}", entry.path.display()))
                                                .color(theme::TEXT_MUTED)
                                                .small(),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(entry.path.display().to_string());
                                    ui.label(
                                        RichText::new(format!("Size on disk: {} KB", entry.file_size / 1024))
                                            .color(theme::TEXT_MUTED),
                                    );
                                    if let Some(cleaned) = &entry.cleaned_to {
                                        ui.add_space(6.0);
                                        ui.colored_label(
                                            theme::SUCCESS,
                                            format!("✔ Cleaned copy saved: {}", cleaned.display()),
                                        );
                                        if entry.removed_fields.is_empty() {
                                            ui.label(
                                                RichText::new("Nothing needed removing.")
                                                    .color(theme::TEXT_MUTED)
                                                    .small(),
                                            );
                                        }
                                    }
                                });
                            });

                        ui.add_space(4.0);

                        ui.vertical(|ui| {
                            ui.label(RichText::new("METADATA").size(12.0).strong().color(theme::TEXT_MUTED));
                            ui.add_space(6.0);

                            if entry.has_gps {
                                egui::Frame::default()
                                    .fill(theme::DANGER.gamma_multiply(0.18))
                                    .stroke(Stroke::new(1.0_f32, theme::DANGER))
                                    .rounding(Rounding::same(8.0))
                                    .inner_margin(Margin::symmetric(12.0, 8.0))
                                    .show(ui, |ui| {
                                        let noun = if entry.is_video { "video" } else { "photo" };
                                        ui.label(
                                            RichText::new(format!(
                                                "⚠ This {noun} contains GPS location data — it reveals where the {noun} was taken."
                                            ))
                                            .color(theme::TEXT)
                                            .strong(),
                                        );
                                    });
                                ui.add_space(6.0);
                            }
                            if entry.high_risk_count > 0 || entry.medium_risk_count > 0 {
                                ui.label(
                                    RichText::new(format!(
                                        "{} high-risk and {} moderate-risk privacy field(s) found (highlighted below).",
                                        entry.high_risk_count, entry.medium_risk_count
                                    ))
                                    .color(theme::TEXT_MUTED),
                                );
                                ui.add_space(4.0);
                            }

                            if entry.fields.is_empty() {
                                ui.label(RichText::new("No EXIF metadata to display.").color(theme::TEXT_MUTED));
                            } else {
                                egui::Grid::new("exif_grid")
                                    .num_columns(2)
                                    .striped(true)
                                    .min_col_width(200.0)
                                    .spacing(egui::vec2(16.0, 6.0))
                                    .show(ui, |ui| {
                                        for field in &entry.fields {
                                            let prefix = match field.privacy {
                                                PrivacyLevel::High => "⚠ ",
                                                PrivacyLevel::Medium => "• ",
                                                PrivacyLevel::None => "",
                                            };
                                            let text_color = match field.privacy {
                                                PrivacyLevel::High => theme::DANGER,
                                                PrivacyLevel::Medium => theme::WARNING,
                                                PrivacyLevel::None => theme::TEXT,
                                            };
                                            let tag_text =
                                                RichText::new(format!("{prefix}{}", field.tag))
                                                    .strong()
                                                    .color(text_color);
                                            let value_text = RichText::new(&field.value).color(theme::TEXT);
                                            ui.label(tag_text);
                                            ui.label(value_text);
                                            ui.end_row();
                                        }
                                    });
                            }
                        });
                    });

                    if entry.cleaned_to.is_some() && !entry.removed_fields.is_empty() {
                        ui.add_space(12.0);
                        egui::Frame::default()
                            .fill(theme::SUCCESS.gamma_multiply(0.16))
                            .stroke(Stroke::new(1.0_f32, theme::SUCCESS))
                            .rounding(Rounding::same(10.0))
                            .inner_margin(Margin::symmetric(14.0, 12.0))
                            .show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "✔ Removed {} field(s)",
                                            entry.removed_fields.len()
                                        ))
                                        .color(theme::TEXT)
                                        .strong(),
                                    );
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new(entry.removed_fields.join(", ")).color(theme::TEXT_MUTED),
                                    );
                                });
                            });
                    }
                });
            });
    }
}

const ICON_PNG: &[u8] = include_bytes!("../assets/icons/icon_512.png");

fn load_icon() -> egui::IconData {
    let image = image::load_from_memory(ICON_PNG)
        .expect("bundled icon PNG should decode")
        .to_rgba8();
    let (width, height) = image.dimensions();
    egui::IconData {
        rgba: image.into_raw(),
        width,
        height,
    }
}

/// winit's `set_window_icon` is a documented no-op on macOS ("macOS doesn't have
/// window icons"), so `ViewportBuilder::with_icon` alone never changes what shows
/// in the Dock there. Setting it directly via `NSApplication` is what actually
/// makes the Dock/Cmd+Tab icon show our ghost while running — including under
/// plain `cargo run`, not just from a bundled .app.
#[cfg(target_os = "macos")]
fn set_dock_icon() {
    use objc2::AnyThread;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let data = NSData::with_bytes(ICON_PNG);
    let image = NSImage::initWithData(NSImage::alloc(), &data);
    if let Some(image) = image {
        let app = NSApplication::sharedApplication(mtm);
        unsafe { app.setApplicationIconImage(Some(&image)) };
    }
}

#[cfg(not(target_os = "macos"))]
fn set_dock_icon() {}

fn main() -> eframe::Result<()> {
    set_dock_icon();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1120.0, 680.0])
            .with_drag_and_drop(true)
            .with_icon(load_icon()),
        ..Default::default()
    };

    eframe::run_native(
        "Ghostframe",
        options,
        Box::new(|cc| {
            configure_style(&cc.egui_ctx);
            Ok(Box::new(AppState::default()))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_exif_field_count(path: &Path) -> usize {
        let file = fs::File::open(path).unwrap();
        let mut bufreader = std::io::BufReader::new(&file);
        match exif::Reader::new().read_from_container(&mut bufreader) {
            Ok(data) => data.fields().count(),
            Err(_) => 0,
        }
    }

    #[test]
    fn strip_jpeg_removes_exif() {
        let src = Path::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/test.jpg"),
        );
        let dest = Path::new("/tmp/test_stripped.jpg");

        let before = read_exif_field_count(src);
        assert!(before > 0, "fixture should have EXIF fields before stripping");

        strip_file_metadata(src, dest, RemovalMode::All).expect("stripping should succeed");

        let after = read_exif_field_count(dest);
        assert_eq!(after, 0, "EXIF fields should be gone after stripping");

        let img = image::open(dest).expect("stripped file should still be a valid image");
        assert_eq!(img.width(), 400);
        assert_eq!(img.height(), 400);
    }

    #[test]
    fn gps_tag_is_high_privacy() {
        assert_eq!(privacy_level_for(Tag::GPSLatitude), PrivacyLevel::High);
        assert_eq!(privacy_level_for(Tag::GPSLongitude), PrivacyLevel::High);
        assert_eq!(privacy_level_for(Tag::BodySerialNumber), PrivacyLevel::High);
        assert_eq!(privacy_level_for(Tag::Make), PrivacyLevel::Medium);
        assert_eq!(privacy_level_for(Tag::XResolution), PrivacyLevel::None);
    }

    fn read_exif_tags(path: &Path) -> Vec<exif::Tag> {
        let file = fs::File::open(path).unwrap();
        let mut bufreader = std::io::BufReader::new(&file);
        match exif::Reader::new().read_from_container(&mut bufreader) {
            Ok(data) => data.fields().map(|f| f.tag).collect(),
            Err(_) => Vec::new(),
        }
    }

    #[test]
    fn strip_heic_removes_exif_and_gps() {
        let src = Path::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/test.heic"),
        );
        let dest = Path::new("/tmp/test_stripped.heic");

        let before = read_exif_tags(src);
        assert!(
            before.iter().any(|t| privacy_level_for(*t) != PrivacyLevel::None),
            "HEIC fixture should have privacy-sensitive fields before stripping"
        );

        strip_file_metadata(src, dest, RemovalMode::All).expect("stripping HEIC should succeed");

        // little_exif keeps a handful of TIFF-compliance defaults (e.g.
        // resolution) but must remove anything privacy-sensitive, GPS above all.
        let after = read_exif_tags(dest);
        assert!(
            after.iter().all(|t| privacy_level_for(*t) == PrivacyLevel::None),
            "no privacy-sensitive fields should survive stripping, found: {after:?}"
        );
        assert!(
            !after.iter().any(|t| t.context() == ExifContext::Gps),
            "GPS data must be gone after stripping"
        );
    }

    #[test]
    fn heic_preview_decodes_via_sips() {
        let src = Path::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/test.heic"),
        );
        let img = decode_for_preview(src).expect("HEIC preview should decode via sips");
        assert_eq!(img.width(), 400);
        assert_eq!(img.height(), 400);
    }

    #[test]
    fn privacy_only_strip_keeps_benign_fields_removes_sensitive_ones() {
        let src = Path::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/test.jpg"),
        );
        let dest = Path::new("/tmp/test_privacy_only.jpg");

        strip_file_metadata(src, dest, RemovalMode::PrivacyOnly)
            .expect("privacy-only stripping should succeed");

        let after = read_exif_tags(dest);
        assert!(
            !after.iter().any(|t| t.context() == ExifContext::Gps),
            "GPS must be removed in privacy-only mode, found: {after:?}"
        );
        assert!(!after.contains(&Tag::Make), "Make must be removed in privacy-only mode");
        assert!(!after.contains(&Tag::Model), "Model must be removed in privacy-only mode");
        assert!(
            after.contains(&Tag::XResolution),
            "benign XResolution should survive privacy-only removal, found: {after:?}"
        );

        let img = image::open(dest).expect("privacy-only stripped file should still be a valid image");
        assert_eq!(img.width(), 400);
        assert_eq!(img.height(), 400);
    }

    #[test]
    fn humanize_tag_name_splits_camel_case_and_acronyms() {
        assert_eq!(humanize_tag_name("GPSLatitude (primary)"), "GPS Latitude");
        assert_eq!(humanize_tag_name("DateTimeOriginal (primary)"), "Date Time Original");
        assert_eq!(humanize_tag_name("ImageUniqueID (primary)"), "Image Unique ID");
        assert_eq!(humanize_tag_name("Make (primary)"), "Make");
    }

    #[test]
    fn compute_removed_summary_lists_gps_and_camera_fields() {
        let src = Path::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/test.jpg"),
        );
        let dest = Path::new("/tmp/test_summary.jpg");

        let before = read_exif_fields(src);
        strip_file_metadata(src, dest, RemovalMode::All).expect("stripping should succeed");
        let removed = compute_removed_summary(&before, dest);

        assert!(
            removed.iter().any(|r| r.starts_with("GPS")),
            "summary should mention a GPS field, got: {removed:?}"
        );
        assert!(
            removed.contains(&"Make".to_string()),
            "summary should mention Make, got: {removed:?}"
        );
    }

    #[test]
    fn expand_paths_walks_folder_for_supported_images_only() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("nested");
        fs::create_dir(&nested).unwrap();

        let img_path = nested.join("photo.jpg");
        fs::write(&img_path, b"pretend jpeg bytes").unwrap();
        fs::write(dir.path().join("notes.txt"), b"not an image").unwrap();

        let (expanded, truncated) = expand_paths(vec![dir.path().to_path_buf()]);

        assert!(!truncated);
        assert_eq!(expanded, vec![img_path]);
    }

    #[test]
    fn expand_paths_leaves_plain_files_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let img_path = dir.path().join("a.png");
        fs::write(&img_path, b"pretend png bytes").unwrap();

        let (expanded, truncated) = expand_paths(vec![img_path.clone()]);

        assert!(!truncated);
        assert_eq!(expanded, vec![img_path]);
    }

    fn fake_release(tag: &str, asset_names: &[&str]) -> update_check::GithubRelease {
        update_check::GithubRelease {
            tag_name: tag.to_string(),
            assets: asset_names
                .iter()
                .map(|name| update_check::GithubAsset {
                    name: name.to_string(),
                    browser_download_url: format!("https://example.com/{name}"),
                })
                .collect(),
        }
    }

    #[test]
    fn decide_update_finds_newer_version_and_matching_asset() {
        let release = fake_release(
            "v99.0.0",
            &["Ghostframe-macos.zip", "Ghostframe-windows.zip", "ghostframe-linux-x86_64.tar.gz"],
        );
        let info = update_check::decide_update(&release, "0.1.2", update_check::ASSET_NAME)
            .expect("a strictly newer version with a matching asset should be reported");
        assert_eq!(info.version, "v99.0.0");
        assert_eq!(info.asset_name, update_check::ASSET_NAME);
    }

    #[test]
    fn decide_update_ignores_same_or_older_version() {
        let release = fake_release("v0.1.2", &[update_check::ASSET_NAME]);
        assert!(
            update_check::decide_update(&release, "0.1.2", update_check::ASSET_NAME).is_none(),
            "the currently running version should never be reported as an update"
        );

        let older = fake_release("v0.1.0", &[update_check::ASSET_NAME]);
        assert!(
            update_check::decide_update(&older, "0.1.2", update_check::ASSET_NAME).is_none(),
            "an older release tag must never be reported as an update"
        );
    }

    #[test]
    fn decide_update_requires_a_matching_asset() {
        let release = fake_release("v99.0.0", &["some-other-platform.zip"]);
        assert!(
            update_check::decide_update(&release, "0.1.2", update_check::ASSET_NAME).is_none(),
            "a release with no asset for this platform should not be reported as installable"
        );
    }

    #[test]
    fn update_config_round_trips_through_json() {
        let config = update_check::Config {
            check_for_updates: true,
        };
        let json = serde_json::to_string(&config).unwrap();
        let parsed: update_check::Config = serde_json::from_str(&json).unwrap();
        assert!(parsed.check_for_updates);
    }

    #[test]
    fn is_video_like_recognizes_common_phone_video_extensions() {
        assert!(is_video_like("mp4"));
        assert!(is_video_like("mov"));
        assert!(is_video_like("m4v"));
        assert!(is_video_like("3gp"));
        assert!(!is_video_like("jpg"));
        assert!(!is_video_like("heic"));
    }

    #[test]
    fn read_video_metadata_finds_gps_make_model_and_dimensions() {
        let src = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/test.mp4"));
        let meta = read_video_metadata(src);

        assert!(meta.width.is_some(), "video width should be read from the track header");
        assert!(meta.height.is_some(), "video height should be read from the track header");

        let has_gps = meta.fields.iter().any(|f| f.is_gps);
        assert!(has_gps, "GPS field should be present, found: {:?}", meta.fields.iter().map(|f| &f.tag).collect::<Vec<_>>());

        let make = meta.fields.iter().find(|f| f.tag == "Make");
        assert_eq!(make.map(|f| f.value.as_str()), Some("iPhone TestCam"));

        let model = meta.fields.iter().find(|f| f.tag == "Model");
        assert_eq!(model.map(|f| f.value.as_str()), Some("iPhone 99 Pro"));
    }

    #[test]
    fn video_privacy_level_flags_gps_and_identifying_fields() {
        use nom_exif::TrackInfoTag;

        assert_eq!(video_privacy_level(TrackInfoTag::GpsIso6709), PrivacyLevel::High);
        assert_eq!(video_privacy_level(TrackInfoTag::Make), PrivacyLevel::Medium);
        assert_eq!(video_privacy_level(TrackInfoTag::Model), PrivacyLevel::Medium);
        assert_eq!(video_privacy_level(TrackInfoTag::Width), PrivacyLevel::None);
        assert_eq!(video_privacy_level(TrackInfoTag::Height), PrivacyLevel::None);
    }

    #[test]
    fn load_entry_marks_video_files_as_view_only_with_no_texture() {
        let ctx = egui::Context::default();
        let src = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/test.mp4"));
        let entry = load_entry(&ctx, src.to_path_buf());

        assert!(entry.is_video);
        assert!(entry.texture.is_none(), "videos should never get a decoded preview texture");
        assert!(entry.has_gps, "the fixture has GPS metadata, load_entry should detect it");
        assert!(entry.has_metadata);
    }

    #[test]
    fn strip_video_metadata_without_ffmpeg_gives_a_clear_message() {
        if ffmpeg_available() {
            // Can't test the "ffmpeg missing" path on a machine that has it —
            // covered instead by the *_with_ffmpeg tests below.
            return;
        }
        let src = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/test.mp4"));
        let dest = Path::new("/tmp/test_video_strip_no_ffmpeg.mp4");

        let err = strip_file_metadata(src, dest, RemovalMode::All)
            .expect_err("should fail cleanly when ffmpeg isn't installed");
        assert!(
            err.to_lowercase().contains("ffmpeg"),
            "error should mention ffmpeg, got: {err}"
        );
    }

    /// These exercise the real ffmpeg subprocess end-to-end, so they only run
    /// on machines that have it installed (same opt-in spirit as the feature
    /// itself) — CI doesn't, so this is a no-op skip there, not a hard failure.
    #[test]
    fn strip_video_metadata_all_with_ffmpeg_removes_gps_make_model() {
        if !ffmpeg_available() {
            return;
        }
        let src = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/test.mp4"));
        let dest = Path::new("/tmp/test_video_strip_all.mp4");

        let before = read_video_metadata(src).fields;
        strip_file_metadata(src, dest, RemovalMode::All).expect("ffmpeg strip should succeed");

        let after = read_video_metadata(dest);
        assert!(
            !after.fields.iter().any(|f| f.is_gps),
            "GPS must be gone, found: {:?}",
            after.fields.iter().map(|f| &f.tag).collect::<Vec<_>>()
        );
        assert!(
            !after.fields.iter().any(|f| f.tag == "Make" || f.tag == "Model"),
            "Make/Model must be gone, found: {:?}",
            after.fields.iter().map(|f| &f.tag).collect::<Vec<_>>()
        );

        // mvhd/tkhd always carry *some* creation timestamp (mandatory structural
        // field, not optional metadata) — ffmpeg zeroes it rather than removing
        // it, so it's still "present" as a tag but with a changed (null) value.
        // compute_removed_summary understands this; assert through it instead of
        // checking raw tag presence.
        let removed = compute_removed_summary(&before, dest);
        assert!(removed.contains(&"GPS Location".to_string()), "removed list: {removed:?}");
        assert!(removed.contains(&"Make".to_string()), "removed list: {removed:?}");
        assert!(removed.contains(&"Model".to_string()), "removed list: {removed:?}");
        assert!(removed.contains(&"Create Date".to_string()), "removed list: {removed:?}");

        // Stream properties aren't "metadata" and must survive a lossless remux.
        assert!(after.width.is_some(), "width should survive stripping (it's a stream property, not metadata)");
        assert!(
            !removed.iter().any(|r| r == "Width" || r == "Height" || r == "Duration (ms)"),
            "harmless stream properties should never be reported as removed, got: {removed:?}"
        );

        let dest_size = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
        assert!(dest_size > 0, "stripped video file should not be empty");
    }

    #[test]
    fn strip_video_metadata_privacy_only_with_ffmpeg_keeps_dimensions_removes_gps() {
        if !ffmpeg_available() {
            return;
        }
        let src = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/test.mp4"));
        let dest = Path::new("/tmp/test_video_strip_privacy_only.mp4");

        strip_file_metadata(src, dest, RemovalMode::PrivacyOnly)
            .expect("ffmpeg privacy-only strip should succeed");

        let after = read_video_metadata(dest);
        assert!(
            !after.fields.iter().any(|f| f.is_gps),
            "GPS must be gone after privacy-only strip, found: {:?}",
            after.fields.iter().map(|f| &f.tag).collect::<Vec<_>>()
        );
        let make = after.fields.iter().find(|f| f.tag == "Make");
        assert!(
            make.is_none(),
            "Make should be cleared in privacy-only mode, found value: {:?}",
            make.map(|f| &f.value)
        );
        assert!(after.width.is_some(), "dimensions should survive privacy-only stripping");
    }
}
