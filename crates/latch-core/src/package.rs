use crate::crypto::{bytes_to_hex, sha256};
use crate::{EffectsConfig, LatchConfig, ThemeConfig};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const PACKAGE_FORMAT_VERSION: u32 = 1;
pub const MAX_DIET_ASSET_BYTES: usize = 2 * 1024 * 1024;

/// F2 + F5: Tekil veya parcali mikro paket turleri.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PackageKind {
    #[default]
    Theme,
    Preset,
    Palette,
    Prefab,
}

impl PackageKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Theme => "theme",
            Self::Preset => "preset",
            Self::Palette => "palette",
            Self::Prefab => "prefab",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "theme" | "tema" => Some(Self::Theme),
            "preset" | "efekt" => Some(Self::Preset),
            "palette" | "palet" => Some(Self::Palette),
            "prefab" | "widget" => Some(Self::Prefab),
            _ => None,
        }
    }
}

/// K3: Paket iceriginin istedigi sistem yetkileri.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PackagePermissions {
    pub hooks: bool,
    pub bundled_wallpaper: bool,
    pub custom_font: bool,
}

/// F3: Ihtiyac bildirimi ve gelecege dayaniklilik manifestosu.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PackageManifest {
    pub format_version: u32,
    pub min_latch_version: String,
    pub kind: PackageKind,
    pub name: String,
    pub author: String,
    pub description: String,
    pub diet_applied: bool,
    pub required_features: Vec<String>,
    pub permissions: PackagePermissions,
    pub files: BTreeMap<String, String>,
}

impl Default for PackageManifest {
    fn default() -> Self {
        Self {
            format_version: PACKAGE_FORMAT_VERSION,
            min_latch_version: env!("CARGO_PKG_VERSION").to_owned(),
            kind: PackageKind::Theme,
            name: "soft-edge-custom".into(),
            author: "Undetox57".into(),
            description: "Latch .latch tema paketi".into(),
            diet_applied: false,
            required_features: Vec::new(),
            permissions: PackagePermissions::default(),
            files: BTreeMap::new(),
        }
    }
}

/// F5: Kendi widget'ini paketle (Prefab Sistemi) tanimi.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PrefabSpec {
    pub id: String,
    pub title: String,
    pub data_source: String,
    pub accent: String,
    pub service_toggle: Option<String>,
    pub sound_cue: Option<String>,
    pub wallpaper_asset: Option<String>,
}

impl Default for PrefabSpec {
    fn default() -> Self {
        Self {
            id: "custom-widget".into(),
            title: "Özel Widget".into(),
            data_source: "battery".into(),
            accent: "#d6b88d".into(),
            service_toggle: None,
            sound_cue: None,
            wallpaper_asset: None,
        }
    }
}

pub struct ExportOptions {
    pub kind: PackageKind,
    pub name: String,
    pub author: String,
    pub description: String,
    pub include_wallpaper: bool,
    pub potato_diet: bool,
}

pub struct ImportOptions {
    pub allow_hooks: bool,
    pub library_root: PathBuf,
}

#[derive(Debug, Clone)]
pub struct PackageReport {
    pub manifest: PackageManifest,
    pub total_bytes: usize,
    pub entry_sizes: BTreeMap<String, usize>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ImportResult {
    pub manifest: PackageManifest,
    pub installed_dir: PathBuf,
    pub stripped_hooks: usize,
    pub merged_config: Option<LatchConfig>,
    pub prefab: Option<PrefabSpec>,
}

pub fn default_library_root() -> PathBuf {
    if let Some(xdg_data) = std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|s| !s.is_empty())
    {
        return PathBuf::from(xdg_data).join("latch");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".local/share/latch");
    }
    std::env::temp_dir().join("latch-data")
}

/// F1 + F2 + F3 + F4 + F6: Mevcut ayardan tek dosyalik seffaf .latch arsivi uretir.
pub fn export_config_package(
    config: &LatchConfig,
    output_path: &Path,
    opts: &ExportOptions,
) -> Result<PackageManifest, String> {
    let mut entries: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut required_features = Vec::new();
    let mut permissions = PackagePermissions::default();

    let mut cfg = config.clone();
    if opts.potato_diet {
        apply_potato_config_diet(&mut cfg);
    }

    match opts.kind {
        PackageKind::Theme => {
            permissions.hooks = cfg.hooks.active_count() > 0;
            permissions.custom_font = cfg.theme.font_path.is_some();

            if opts.include_wallpaper
                && let Some(wp_path) = cfg.general.wallpaper.clone()
                && wp_path.is_file()
            {
                let ext = wp_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(str::to_ascii_lowercase)
                    .filter(|e| matches!(e.as_str(), "jpg" | "jpeg" | "png"))
                    .unwrap_or_else(|| "jpg".into());
                let raw_img = fs::read(&wp_path).map_err(|err| {
                    format!("Duvar kagidi okunamadi ({}): {err}", wp_path.display())
                })?;
                let final_img = if opts.potato_diet {
                    strip_jpeg_metadata(&raw_img)
                } else {
                    raw_img
                };
                if opts.potato_diet && final_img.len() > MAX_DIET_ASSET_BYTES {
                    return Err(format!(
                        "F4 Patates PC Diyeti: duvar kagidi boyutu {} KB (sinir: {} KB). Daha hafif bir gorsel secin veya --no-diet kullanin.",
                        final_img.len() / 1024,
                        MAX_DIET_ASSET_BYTES / 1024
                    ));
                }
                let asset_rel = format!("assets/wallpaper.{ext}");
                cfg.general.wallpaper = Some(PathBuf::from(&asset_rel));
                entries.insert(asset_rel, final_img);
                permissions.bundled_wallpaper = true;
                required_features.push("wallpaper".into());
            } else {
                cfg.general.wallpaper = None;
            }

            if cfg.effects.needs_continuous_animation() || cfg.effects.resolved().blur_radius > 0 {
                required_features.push("effects".into());
            }

            let toml_bytes = toml::to_string_pretty(&cfg)
                .map_err(|err| format!("Tema serilestirilemedi: {err}"))?
                .into_bytes();
            entries.insert("theme.toml".into(), toml_bytes);
        }
        PackageKind::Preset => {
            required_features.push("effects".into());
            let toml_bytes = toml::to_string_pretty(&cfg.effects)
                .map_err(|err| format!("Efekt paketi serilestirilemedi: {err}"))?
                .into_bytes();
            entries.insert("preset.toml".into(), toml_bytes);
        }
        PackageKind::Palette => {
            let toml_bytes = toml::to_string_pretty(&cfg.theme)
                .map_err(|err| format!("Palet serilestirilemedi: {err}"))?
                .into_bytes();
            entries.insert("palette.toml".into(), toml_bytes);
        }
        PackageKind::Prefab => {
            return Err("Prefab paketlemek icin `export_prefab_package` kullanin.".into());
        }
    }

    let mut manifest = PackageManifest {
        format_version: PACKAGE_FORMAT_VERSION,
        min_latch_version: env!("CARGO_PKG_VERSION").to_owned(),
        kind: opts.kind,
        name: sanitize_slug(&opts.name),
        author: opts.author.clone(),
        description: opts.description.clone(),
        diet_applied: opts.potato_diet,
        required_features,
        permissions,
        files: BTreeMap::new(),
    };

    for (name, bytes) in &entries {
        manifest
            .files
            .insert(name.clone(), bytes_to_hex(&sha256(bytes)));
    }

    write_latch_archive(output_path, &manifest, &entries)?;
    Ok(manifest)
}

/// F5: Kendi widget'ini (Prefab) .latch mikro paketi olarak disa aktarir.
pub fn export_prefab_package(
    spec: &PrefabSpec,
    output_path: &Path,
    author: &str,
) -> Result<PackageManifest, String> {
    let mut entries: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let toml_bytes = toml::to_string_pretty(spec)
        .map_err(|err| format!("Prefab serilestirilemedi: {err}"))?
        .into_bytes();
    entries.insert("prefab.toml".into(), toml_bytes);

    let mut files = BTreeMap::new();
    for (name, bytes) in &entries {
        files.insert(name.clone(), bytes_to_hex(&sha256(bytes)));
    }

    let manifest = PackageManifest {
        format_version: PACKAGE_FORMAT_VERSION,
        min_latch_version: env!("CARGO_PKG_VERSION").to_owned(),
        kind: PackageKind::Prefab,
        name: sanitize_slug(&spec.id),
        author: author.to_owned(),
        description: format!("Latch Prefab Widget: {}", spec.title),
        diet_applied: true,
        required_features: vec!["prefab".into()],
        permissions: PackagePermissions::default(),
        files,
    };

    write_latch_archive(output_path, &manifest, &entries)?;
    Ok(manifest)
}

/// F1 + F3 + K3: .latch paketini acmadan guvenlik ve butunluk acisindan denetler.
pub fn inspect_package(archive_path: &Path) -> Result<PackageReport, String> {
    let raw = fs::read(archive_path)
        .map_err(|err| format!("Paket okunamadi ({}): {err}", archive_path.display()))?;
    let total_bytes = raw.len();
    let entries = read_tar_archive(&raw)?;

    let manifest_bytes = entries
        .get("manifest.toml")
        .ok_or_else(|| "Gecersiz .latch paketi: manifest.toml eksik.".to_owned())?;
    let manifest_str = std::str::from_utf8(manifest_bytes)
        .map_err(|_| "manifest.toml gecerli UTF-8 degil.".to_owned())?;
    let manifest: PackageManifest =
        toml::from_str(manifest_str).map_err(|err| format!("manifest.toml bozuk: {err}"))?;

    if manifest.format_version > PACKAGE_FORMAT_VERSION {
        return Err(format!(
            "Paket format surumu (v{}) bu Latch surumunden (v{PACKAGE_FORMAT_VERSION}) daha yeni.",
            manifest.format_version
        ));
    }

    verify_manifest_hashes(&manifest, &entries)?;

    let mut warnings = Vec::new();
    if manifest.permissions.hooks {
        warnings.push(
            "K3 UYARI: Paket [hooks] kabuk komutlari iceriyor; --allow-hooks verilmezse otomatik sokulur."
                .into(),
        );
    }
    if !is_version_compatible(&manifest.min_latch_version, env!("CARGO_PKG_VERSION")) {
        warnings.push(format!(
            "F3 UYARI: Paket en az Latch v{} istiyor (mevcut: v{}).",
            manifest.min_latch_version,
            env!("CARGO_PKG_VERSION")
        ));
    }

    let entry_sizes = entries.iter().map(|(k, v)| (k.clone(), v.len())).collect();

    Ok(PackageReport {
        manifest,
        total_bytes,
        entry_sizes,
        warnings,
    })
}

/// K3 + F1–F6: Paketi dogrular, izin kalkanindan gecirir ve yerel kutuphaneye kurar.
pub fn import_package(
    archive_path: &Path,
    base_config: &LatchConfig,
    opts: &ImportOptions,
) -> Result<ImportResult, String> {
    let raw = fs::read(archive_path)
        .map_err(|err| format!("Paket okunamadi ({}): {err}", archive_path.display()))?;
    let entries = read_tar_archive(&raw)?;

    let manifest_bytes = entries
        .get("manifest.toml")
        .ok_or_else(|| "Gecersiz .latch paketi: manifest.toml eksik.".to_owned())?;
    let manifest: PackageManifest = toml::from_str(
        std::str::from_utf8(manifest_bytes)
            .map_err(|_| "manifest.toml gecerli UTF-8 degil.".to_owned())?,
    )
    .map_err(|err| format!("manifest.toml bozuk: {err}"))?;

    if manifest.format_version > PACKAGE_FORMAT_VERSION {
        return Err(format!(
            "Paket format surumu (v{}) desteklenmiyor.",
            manifest.format_version
        ));
    }
    verify_manifest_hashes(&manifest, &entries)?;

    let slug = sanitize_slug(&manifest.name);
    let bucket = match manifest.kind {
        PackageKind::Prefab => "prefabs",
        _ => "themes",
    };
    let installed_dir = opts.library_root.join(bucket).join(&slug);
    fs::create_dir_all(&installed_dir)
        .map_err(|err| format!("Kutuphane dizini olusturulamadi: {err}"))?;

    for (rel_path, content) in &entries {
        validate_safe_rel_path(rel_path)?;
        let target = installed_dir.join(rel_path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|err| format!("Alt dizin olusturulamadi: {err}"))?;
        }
        fs::write(&target, content)
            .map_err(|err| format!("Paket dosyasi yazilamadi ({rel_path}): {err}"))?;
    }

    let mut stripped_hooks = 0;
    let mut merged_config = None;
    let mut prefab = None;

    match manifest.kind {
        PackageKind::Theme => {
            let theme_bytes = entries
                .get("theme.toml")
                .ok_or_else(|| "Tema paketinde theme.toml bulunamadi.".to_owned())?;
            let theme_str = std::str::from_utf8(theme_bytes)
                .map_err(|_| "theme.toml UTF-8 degil.".to_owned())?;
            let (mut imported_cfg, _) = crate::parse_and_migrate_toml(theme_str)?;

            // K3 Izin Kalkani: acik izin verilmedikce harici tema kabuk kancalari calistiramaz.
            if !opts.allow_hooks {
                stripped_hooks = imported_cfg.hooks.active_count();
                imported_cfg.hooks = crate::HooksConfig::default();
            }

            if let Some(wp_rel) = imported_cfg.general.wallpaper.clone() {
                if let Some(rel_str) = wp_rel.to_str()
                    && entries.contains_key(rel_str)
                {
                    imported_cfg.general.wallpaper = Some(installed_dir.join(rel_str));
                } else {
                    imported_cfg.general.wallpaper = None;
                }
            }

            // Kullanici PAM ve zorunlu on-test guvenlik politikasi asla dusurulemez.
            imported_cfg.general.require_pretest = base_config.general.require_pretest;
            imported_cfg.general.pam_service = base_config.general.pam_service.clone();

            imported_cfg
                .validate()
                .map_err(|errs| format!("Ice aktarilan tema gecersiz: {}", errs.join("; ")))?;
            merged_config = Some(imported_cfg);
        }
        PackageKind::Preset => {
            let bytes = entries
                .get("preset.toml")
                .ok_or_else(|| "Efekt paketinde preset.toml bulunamadi.".to_owned())?;
            let effects: EffectsConfig = toml::from_str(
                std::str::from_utf8(bytes).map_err(|_| "preset.toml UTF-8 degil.".to_owned())?,
            )
            .map_err(|err| format!("preset.toml bozuk: {err}"))?;
            let mut next = base_config.clone();
            next.effects = effects;
            next.validate()
                .map_err(|errs| format!("Efekt paketi gecersiz: {}", errs.join("; ")))?;
            merged_config = Some(next);
        }
        PackageKind::Palette => {
            let bytes = entries
                .get("palette.toml")
                .ok_or_else(|| "Palet paketinde palette.toml bulunamadi.".to_owned())?;
            let theme: ThemeConfig = toml::from_str(
                std::str::from_utf8(bytes).map_err(|_| "palette.toml UTF-8 degil.".to_owned())?,
            )
            .map_err(|err| format!("palette.toml bozuk: {err}"))?;
            let mut next = base_config.clone();
            next.theme = theme;
            next.validate()
                .map_err(|errs| format!("Palet paketi gecersiz: {}", errs.join("; ")))?;
            merged_config = Some(next);
        }
        PackageKind::Prefab => {
            let bytes = entries
                .get("prefab.toml")
                .ok_or_else(|| "Prefab paketinde prefab.toml bulunamadi.".to_owned())?;
            let spec: PrefabSpec = toml::from_str(
                std::str::from_utf8(bytes).map_err(|_| "prefab.toml UTF-8 degil.".to_owned())?,
            )
            .map_err(|err| format!("prefab.toml bozuk: {err}"))?;
            prefab = Some(spec);
        }
    }

    Ok(ImportResult {
        manifest,
        installed_dir,
        stripped_hooks,
        merged_config,
        prefab,
    })
}

fn apply_potato_config_diet(cfg: &mut LatchConfig) {
    cfg.performance.max_fps = cfg.performance.max_fps.min(30);
    cfg.performance.idle_drop_seconds = cfg.performance.idle_drop_seconds.min(8);
    cfg.performance.battery_saver_effects = true;
    cfg.effects.blur_radius = cfg.effects.blur_radius.min(6);
}

/// F4: JPEG dosyalarindan gereksiz EXIF/XMP/yorum bloklarini kayipsiz temizler.
pub fn strip_jpeg_metadata(data: &[u8]) -> Vec<u8> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return data.to_vec();
    }
    let mut out = Vec::with_capacity(data.len());
    out.extend_from_slice(&[0xFF, 0xD8]);
    let mut i = 2_usize;

    while i + 1 < data.len() {
        if data[i] != 0xFF {
            return data.to_vec();
        }
        while i < data.len() && data[i] == 0xFF {
            i += 1;
        }
        if i >= data.len() {
            break;
        }
        let marker = data[i];
        i += 1;

        if marker == 0xDA || marker == 0xD9 {
            out.push(0xFF);
            out.push(marker);
            out.extend_from_slice(&data[i..]);
            return out;
        }
        if marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            out.push(0xFF);
            out.push(marker);
            continue;
        }
        if i + 2 > data.len() {
            return data.to_vec();
        }
        let seg_len = usize::from(u16::from_be_bytes([data[i], data[i + 1]]));
        if seg_len < 2 || i + seg_len > data.len() {
            return data.to_vec();
        }
        if !matches!(marker, 0xE1 | 0xED | 0xEE | 0xFE) {
            out.push(0xFF);
            out.push(marker);
            out.extend_from_slice(&data[i..i + seg_len]);
        }
        i += seg_len;
    }

    out
}

fn verify_manifest_hashes(
    manifest: &PackageManifest,
    entries: &BTreeMap<String, Vec<u8>>,
) -> Result<(), String> {
    for (file_name, expected_hex) in &manifest.files {
        validate_safe_rel_path(file_name)?;
        let content = entries
            .get(file_name)
            .ok_or_else(|| format!("Manifestoda listelenen dosya eksik: {file_name}"))?;
        let actual_hex = bytes_to_hex(&sha256(content));
        if !actual_hex.eq_ignore_ascii_case(expected_hex) {
            return Err(format!(
                "SHA-256 butunluk hatasi ({file_name}): paket bozulmus veya degistirilmis."
            ));
        }
    }
    Ok(())
}

fn validate_safe_rel_path(rel: &str) -> Result<(), String> {
    if rel.is_empty() || rel.len() > 99 || rel.contains('\0') || rel.contains('\\') {
        return Err(format!("K3 guvenli olmayan paket yolu reddedildi: {rel}"));
    }
    let path = Path::new(rel);
    if path.is_absolute() {
        return Err(format!("K3 mutlak yol reddedildi: {rel}"));
    }
    for comp in path.components() {
        match comp {
            Component::Normal(_) => {}
            _ => return Err(format!("K3 yol kacisi reddedildi: {rel}")),
        }
    }
    Ok(())
}

fn sanitize_slug(raw: &str) -> String {
    let slug: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "latch-pack".into()
    } else {
        trimmed.chars().take(48).collect()
    }
}

fn is_version_compatible(required: &str, current: &str) -> bool {
    let parse = |s: &str| -> (u32, u32, u32) {
        let mut it = s
            .trim_start_matches('v')
            .split('.')
            .map(|p| p.parse::<u32>().unwrap_or(0));
        (
            it.next().unwrap_or(0),
            it.next().unwrap_or(0),
            it.next().unwrap_or(0),
        )
    };
    parse(current) >= parse(required)
}

fn write_latch_archive(
    output_path: &Path,
    manifest: &PackageManifest,
    entries: &BTreeMap<String, Vec<u8>>,
) -> Result<(), String> {
    let manifest_bytes = toml::to_string_pretty(manifest)
        .map_err(|err| format!("Manifesto serilestirilemedi: {err}"))?
        .into_bytes();

    let mut archive = Vec::new();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    append_tar_entry(&mut archive, "manifest.toml", &manifest_bytes, now)?;
    for (name, content) in entries {
        append_tar_entry(&mut archive, name, content, now)?;
    }
    archive.resize(archive.len() + 1024, 0);

    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|err| format!("Cikti dizini olusturulamadi: {err}"))?;
    }
    fs::write(output_path, archive)
        .map_err(|err| format!("Paket yazilamadi ({}): {err}", output_path.display()))
}

fn append_tar_entry(out: &mut Vec<u8>, name: &str, data: &[u8], mtime: u64) -> Result<(), String> {
    validate_safe_rel_path(name)?;
    let mut header = [0_u8; 512];
    header[..name.len()].copy_from_slice(name.as_bytes());
    header[100..108].copy_from_slice(b"0000644\0");
    header[108..116].copy_from_slice(b"0000000\0");
    header[116..124].copy_from_slice(b"0000000\0");

    let size_oct = format!("{:011o}\0", data.len());
    header[124..136].copy_from_slice(size_oct.as_bytes());

    let mtime_oct = format!("{mtime:011o}\0");
    header[136..148].copy_from_slice(mtime_oct.as_bytes());

    header[148..156].fill(b' ');
    header[156] = b'0';
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");

    let chksum: u32 = header.iter().map(|&b| u32::from(b)).sum();
    let chk_oct = format!("{chksum:06o}\0 ");
    header[148..156].copy_from_slice(chk_oct.as_bytes());

    out.extend_from_slice(&header);
    out.extend_from_slice(data);
    let pad = (512 - (data.len() & 511)) & 511;
    if pad > 0 {
        out.resize(out.len() + pad, 0);
    }
    Ok(())
}

fn read_tar_archive(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut entries = BTreeMap::new();
    let mut offset = 0_usize;

    while offset + 512 <= bytes.len() {
        let header = &bytes[offset..offset + 512];
        if header.iter().all(|&b| b == 0) {
            break;
        }

        let stored_chk = parse_tar_octal(&header[148..156])
            .ok_or_else(|| "Arsiv baslik saglama toplami gecersiz.".to_owned())?;
        let computed_chk: u64 = header
            .iter()
            .enumerate()
            .map(|(i, &b)| {
                if (148..156).contains(&i) {
                    u64::from(b' ')
                } else {
                    u64::from(b)
                }
            })
            .sum();
        if stored_chk != computed_chk {
            return Err("Gecersiz .latch arsivi: TAR baslik checksum uyusmuyor.".into());
        }

        let name_end = header[..100].iter().position(|&b| b == 0).unwrap_or(100);
        let name = std::str::from_utf8(&header[..name_end])
            .map_err(|_| "Arsiv dosya adi UTF-8 degil.".to_owned())?;
        validate_safe_rel_path(name)?;

        let size = parse_tar_octal(&header[124..136])
            .ok_or_else(|| format!("Arsiv dosya boyutu okunamadi: {name}"))?
            as usize;

        let data_start = offset + 512;
        let data_end = data_start
            .checked_add(size)
            .ok_or_else(|| "Arsiv boyut tasmasi.".to_owned())?;
        if data_end > bytes.len() {
            return Err(format!("Arsiv eksik/kesilmis: {name}"));
        }

        entries.insert(name.to_owned(), bytes[data_start..data_end].to_vec());
        let padded = (size + 511) & !511;
        offset = data_start + padded;
    }

    Ok(entries)
}

fn parse_tar_octal(field: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(field).ok()?;
    let trimmed = text.trim_matches(|c: char| c == '\0' || c.is_ascii_whitespace());
    if trimmed.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(trimmed, 8).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latch_archive_roundtrip_and_k3_hook_stripping() {
        let tmp = std::env::temp_dir().join("latch_unit_test_pack");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let pack_path = tmp.join("cyber.latch");
        let mut cfg = LatchConfig::default();
        cfg.hooks.on_unlock = Some("echo tehlikeli".into());
        cfg.performance.max_fps = 60;
        cfg.effects.blur_radius = 12;

        let manifest = export_config_package(
            &cfg,
            &pack_path,
            &ExportOptions {
                kind: PackageKind::Theme,
                name: "Cyber Soft".into(),
                author: "Undetox57".into(),
                description: "Test paketi".into(),
                include_wallpaper: false,
                potato_diet: true,
            },
        )
        .expect("export basarili olmali");
        assert!(manifest.permissions.hooks);
        assert!(manifest.diet_applied);

        let report = inspect_package(&pack_path).expect("inspect basarili olmali");
        assert_eq!(report.manifest.name, "cyber-soft");
        assert!(!report.warnings.is_empty());

        let lib_dir = tmp.join("lib");
        let imported = import_package(
            &pack_path,
            &LatchConfig::default(),
            &ImportOptions {
                allow_hooks: false,
                library_root: lib_dir,
            },
        )
        .expect("import basarili olmali");

        assert_eq!(imported.stripped_hooks, 1);
        let merged = imported.merged_config.unwrap();
        assert_eq!(merged.hooks.active_count(), 0);
        assert!(merged.performance.max_fps <= 30);
        assert!(merged.effects.blur_radius <= 6);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn f4_jpeg_metadata_stripper_removes_exif_and_com() {
        let mut fake_jpg = vec![0xFF, 0xD8];
        // APP1 EXIF segment (length 6: 2 len + 4 payload)
        fake_jpg.extend_from_slice(&[0xFF, 0xE1, 0x00, 0x06, b'E', b'x', b'i', b'f']);
        // COM segment
        fake_jpg.extend_from_slice(&[0xFF, 0xFE, 0x00, 0x04, b'h', b'i']);
        // SOS + image bytes + EOI
        fake_jpg.extend_from_slice(&[0xFF, 0xDA, 0x11, 0x22, 0xFF, 0xD9]);

        let clean = strip_jpeg_metadata(&fake_jpg);
        assert_eq!(clean, vec![0xFF, 0xD8, 0xFF, 0xDA, 0x11, 0x22, 0xFF, 0xD9]);
    }

    #[test]
    fn f5_prefab_package_roundtrip() {
        let tmp = std::env::temp_dir().join("latch_unit_test_prefab");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let pack_path = tmp.join("vpn-led.latch");
        let spec = PrefabSpec {
            id: "vpn-led".into(),
            title: "Tailscale LED".into(),
            data_source: "service:tailscaled".into(),
            accent: "#a3be8c".into(),
            service_toggle: Some("tailscaled".into()),
            sound_cue: None,
            wallpaper_asset: None,
        };
        export_prefab_package(&spec, &pack_path, "Undetox57").unwrap();
        let res = import_package(
            &pack_path,
            &LatchConfig::default(),
            &ImportOptions {
                allow_hooks: false,
                library_root: tmp.join("lib"),
            },
        )
        .unwrap();
        assert_eq!(res.prefab.unwrap().title, "Tailscale LED");

        let _ = fs::remove_dir_all(&tmp);
    }
}
