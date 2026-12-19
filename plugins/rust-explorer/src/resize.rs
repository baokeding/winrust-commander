//! "Resize pictures" (the PowerToys Image Resizer): a size from a short list, and each picture is saved again next to
//! itself as "name (size).ext", fitted inside that box with its proportions kept and never enlarged. The original stays.
//! WIC does the work (high-quality cubic); a phone photo's EXIF rotation is applied first, since the copy has no EXIF.
//! JPEG, PNG, BMP and TIFF keep their format; anything WIC cannot write (GIF, WebP, HEIC...) becomes PNG.

use super::*;
use windows::{core::{Interface, GUID, PCWSTR}, Win32::{Foundation::GENERIC_READ, Graphics::Imaging::*, System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, StructuredStorage::PROPVARIANT}}};

/// (label, max width, max height) or a percentage when the height is 0.
pub const PRESETS: [(&str, u32, u32); 7] = [
    ("小 Small  854 × 480", 854, 480),
    ("中 Medium  1366 × 768", 1366, 768),
    ("大 Large  1920 × 1080", 1920, 1080),
    ("超大  2560 × 1440", 2560, 1440),
    ("手机 Phone  1080 × 1920", 1080, 1920),
    ("50 %", 50, 0),
    ("25 %", 25, 0),
];

fn tag(i: usize) -> String {
    let (_, w, h) = PRESETS[i];
    if h == 0 { format!("{w}%") } else { format!("{w}x{h}") }
}

/// The size inside the box (or the percentage), proportions kept, never larger than the picture.
pub fn fit(w: u32, h: u32, bw: u32, bh: u32) -> (u32, u32) {
    if bh == 0 {
        return (((w as u64 * bw as u64 / 100) as u32).max(1), ((h as u64 * bw as u64 / 100) as u32).max(1));
    }
    // a portrait box for a portrait picture, a landscape one for a landscape picture
    let (bw, bh) = if (h > w) != (bh > bw) { (bh, bw) } else { (bw, bh) };
    let k = (bw as f64 / w as f64).min(bh as f64 / h as f64).min(1.0);
    (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1))
}

/// "photo (1920x1080).jpg", "(2)" added while the name is taken.
pub fn out_path(p: &Path, tag: &str, ext: &str) -> PathBuf {
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = p.parent().unwrap_or(Path::new("."));
    let mut o = dir.join(format!("{stem} ({tag}).{ext}"));
    let mut n = 2;
    while o.exists() { o = dir.join(format!("{stem} ({tag}) ({n}).{ext}")); n += 1; }
    o
}

/// (container, extension) to write.
fn format_of(p: &Path) -> (GUID, String) {
    let e = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    match e.as_str() {
        "jpg" | "jpeg" | "jpe" | "jfif" => (GUID_ContainerFormatJpeg, e),
        "png" => (GUID_ContainerFormatPng, e),
        "bmp" | "dib" => (GUID_ContainerFormatBmp, e),
        "tif" | "tiff" => (GUID_ContainerFormatTiff, e),
        _ => (GUID_ContainerFormatPng, "png".into()),
    }
}

/// EXIF orientation 3 / 6 / 8 as the turn that undoes it.
unsafe fn turn(frame: &IWICBitmapFrameDecode) -> WICBitmapTransformOptions {
    unsafe {
        let Ok(q) = frame.GetMetadataQueryReader() else { return WICBitmapTransformRotate0 };
        let mut v = PROPVARIANT::default();
        let names = ["/app1/ifd/{ushort=274}", "/ifd/{ushort=274}"];
        for n in names {
            let wn = w(n);
            if q.GetMetadataByName(PCWSTR(wn.as_ptr()), &mut v).is_ok() {
                let o = u16::try_from(&v).unwrap_or(1);
                return match o { 3 => WICBitmapTransformRotate180, 6 => WICBitmapTransformRotate90, 8 => WICBitmapTransformRotate270, _ => WICBitmapTransformRotate0 };
            }
        }
        WICBitmapTransformRotate0
    }
}

/// One picture into the box `preset`; the new file's path.
pub fn resize_one(p: &Path, preset: usize) -> Result<PathBuf, String> {
    let (_, bw, bh) = PRESETS[preset];
    let (container, ext) = format_of(p);
    let out = out_path(p, &tag(preset), &ext);
    let r = unsafe { write(p, &out, bw, bh, container) };
    if r.is_err() { let _ = fs::remove_file(&out); }
    r.map(|_| out).map_err(|e| format!("{}: {e}", p.display()))
}

unsafe fn write(p: &Path, out: &Path, bw: u32, bh: u32, container: GUID) -> windows::core::Result<()> {
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let wp = w(&p.to_string_lossy());
        let dec = f.CreateDecoderFromFilename(PCWSTR(wp.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let frame = dec.GetFrame(0)?;
        let rot = f.CreateBitmapFlipRotator()?;
        rot.Initialize(&frame, turn(&frame))?;
        let (mut w0, mut h0) = (0, 0);
        rot.GetSize(&mut w0, &mut h0)?;
        let (tw, th) = fit(w0, h0, bw, bh);
        let sc = f.CreateBitmapScaler()?;
        sc.Initialize(&rot, tw, th, WICBitmapInterpolationModeHighQualityCubic)?;
        let stream = f.CreateStream()?;
        let wo = w(&out.to_string_lossy());
        stream.InitializeFromFilename(PCWSTR(wo.as_ptr()), windows::Win32::Foundation::GENERIC_WRITE.0)?;
        let enc = f.CreateEncoder(&container, std::ptr::null())?;
        enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let (mut fe, mut props) = (None, None);
        enc.CreateNewFrame(&mut fe, &mut props)?;
        let fe = fe.ok_or_else(windows::core::Error::empty)?;
        fe.Initialize(props.as_ref())?;
        fe.SetSize(tw, th)?;
        let want = if container == GUID_ContainerFormatJpeg { GUID_WICPixelFormat24bppBGR } else { GUID_WICPixelFormat32bppBGRA };
        let mut pf = want;
        fe.SetPixelFormat(&mut pf)?;
        let conv = f.CreateFormatConverter()?;
        conv.Initialize(&sc, &pf, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let src: IWICBitmapSource = conv.cast()?;
        fe.WriteSource(&src, std::ptr::null())?;
        fe.Commit()?;
        enc.Commit()?;
        Ok(())
    }
}

/// The right-click item: the sizes at the pointer, then the work on a thread; the pane is reloaded at the end.
pub unsafe fn menu(h: HWND, paths: Vec<PathBuf>) { unsafe {
    let m = CreatePopupMenu();
    for (i, (label, ..)) in PRESETS.iter().enumerate() {
        AppendMenuW(m, MF_STRING, i + 1, w(label).as_ptr());
    }
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, h, ptr::null());
    DestroyMenu(m);
    if id <= 0 { return; }
    let preset = id as usize - 1;
    let hw = h as isize;
    std::thread::spawn(move || {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let errs: Vec<String> = paths.iter().filter_map(|p| resize_one(p, preset).err()).collect();
        CoUninitialize();
        PostMessageW(hw as HWND, dual::WM_DUAL, 2, 0);
        if !errs.is_empty() {
            let msg = format!("{}\n\n{}", t!("Не удалось изменить размер:", "Could not resize:", zh: "以下图片没能调整大小：", tw: "以下圖片未能調整大小："), errs.join("\n"));
            MessageBoxW(ptr::null_mut(), w(&msg).as_ptr(), w("WinRust").as_ptr(), MB_OK | MB_ICONWARNING);
        }
    });
}}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_inside_the_box_and_never_enlarges() {
        assert_eq!(fit(4000, 3000, 1920, 1080), (1440, 1080));
        assert_eq!(fit(3000, 4000, 1920, 1080), (1080, 1440)); // portrait picture: portrait box
        assert_eq!(fit(800, 600, 1920, 1080), (800, 600));
        assert_eq!(fit(1000, 500, 50, 0), (500, 250));
    }

    #[test]
    fn writes_a_smaller_copy_next_to_the_original() {
        let d = std::env::temp_dir().join(format!("resize-test-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let src = d.join("pic.bmp");
        // a 40 x 20 24-bit BMP
        let (w, h) = (40u32, 20u32);
        let row = (w * 3).div_ceil(4) * 4;
        let mut b = Vec::new();
        b.extend_from_slice(b"BM");
        b.extend_from_slice(&(54 + row * h).to_le_bytes());
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(&54u32.to_le_bytes());
        b.extend_from_slice(&40u32.to_le_bytes());
        b.extend_from_slice(&w.to_le_bytes());
        b.extend_from_slice(&h.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&24u16.to_le_bytes());
        b.extend_from_slice(&[0; 24]);
        b.extend(std::iter::repeat_n(0x80u8, (row * h) as usize));
        fs::write(&src, b).unwrap();
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let out = resize_one(&src, 5).unwrap(); // 50 %
        assert_eq!(out.file_name().unwrap().to_string_lossy(), "pic (50%).bmp");
        let bytes = fs::read(&out).unwrap();
        assert_eq!(u32::from_le_bytes(bytes[18..22].try_into().unwrap()), 20);
        assert!(src.exists());
        let _ = fs::remove_dir_all(&d);
    }
}
