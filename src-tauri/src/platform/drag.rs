// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! Drag files out of Ferrybox into Explorer or any other program.
//!
//! Local files travel as ordinary paths. Remote files do not exist yet, so they
//! are offered as virtual files: the program that receives them reads each one
//! through a stream, and only then is it downloaded.
//!
//! The gesture runs on the window's thread, as Windows expects. The goods live on
//! a thread of their own, and the receiving program pulls the data through that
//! one, so a slow server never freezes the window.

use crate::error::{AppError, Result};
use std::io::Read;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::Marshal::CoMarshalInterThreadInterfaceInStream;
use windows::Win32::System::Com::StructuredStorage::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT, TranslateMessage};
use windows::core::{BOOL, HRESULT, Interface, Ref, implement};

#[derive(Debug, Clone)]
pub struct OutFile {
    /// Relative, with `\` between folders. Already made safe for Windows.
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub mtime: Option<i64>,
}

/// Finds all files that belong to the drag.
pub type Lister = Box<dyn Fn() -> Result<Vec<OutFile>> + Send>;
/// Opens file number `n` for reading. Called on the receiver's behalf.
pub type Reader = Arc<dyn Fn(usize) -> Result<Box<dyn Read + Send>> + Send + Sync>;

fn global(bytes: &[u8]) -> windows::core::Result<HGLOBAL> {
    // Safe: the block is as large as what is copied into it.
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let p = GlobalLock(h);
        if p.is_null() {
            return Err(E_OUTOFMEMORY.into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.cast(), bytes.len());
        let _ = GlobalUnlock(h);
        Ok(h)
    }
}

fn medium(h: HGLOBAL) -> STGMEDIUM {
    STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: h }, pUnkForRelease: ManuallyDrop::new(None) }
}

struct Formats {
    descriptor: u16,
    contents: u16,
    effect: u16,
}
fn formats() -> Formats {
    // Safe: constant names.
    unsafe {
        Formats {
            descriptor: RegisterClipboardFormatW(CFSTR_FILEDESCRIPTORW) as u16,
            contents: RegisterClipboardFormatW(CFSTR_FILECONTENTS) as u16,
            effect: RegisterClipboardFormatW(CFSTR_PREFERREDDROPEFFECT) as u16,
        }
    }
}

enum Goods {
    Paths(Vec<String>),
    Virtual(Lister, Reader),
}

#[implement(IDataObject, IDataObjectAsyncCapability)]
struct Cargo {
    goods: Goods,
    formats: Formats,
    list: OnceLock<Vec<OutFile>>,
    /// The receiver is still copying in the background.
    busy: Arc<AtomicBool>,
}

fn etc(cf: u16, tymed: TYMED) -> FORMATETC {
    FORMATETC { cfFormat: cf, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: tymed.0 as u32 }
}

fn descriptor(files: &[OutFile]) -> Vec<u8> {
    let mut out = (files.len() as u32).to_le_bytes().to_vec();
    for f in files {
        let mut d = FILEDESCRIPTORW {
            dwFlags: (FD_ATTRIBUTES.0 | FD_PROGRESSUI.0) as u32,
            dwFileAttributes: if f.dir { 0x10 } else { 0x80 },
            ..Default::default()
        };
        if !f.dir {
            d.dwFlags |= FD_FILESIZE.0 as u32;
            (d.nFileSizeHigh, d.nFileSizeLow) = ((f.size >> 32) as u32, f.size as u32);
        }
        if let Some(t) = f.mtime.filter(|t| *t > 0) {
            // 100 ns steps since 1601.
            let t = t as u64 * 10_000 + 116_444_736_000_000_000;
            d.dwFlags |= FD_WRITESTIME.0 as u32;
            d.ftLastWriteTime = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
        }
        let name: Vec<u16> = f.name.encode_utf16().take(259).collect();
        let mut field = [0u16; 260];
        field[..name.len()].copy_from_slice(&name);
        d.cFileName = field;
        // Safe: a plain C struct without padding rules of its own (packed).
        out.extend_from_slice(unsafe { std::slice::from_raw_parts((&raw const d).cast::<u8>(), size_of::<FILEDESCRIPTORW>()) });
    }
    out
}

fn hdrop(paths: &[String]) -> Vec<u8> {
    let head = DROPFILES { pFiles: size_of::<DROPFILES>() as u32, fWide: BOOL(1), ..Default::default() };
    // Safe: as above.
    let mut out = unsafe { std::slice::from_raw_parts((&raw const head).cast::<u8>(), size_of::<DROPFILES>()) }.to_vec();
    for p in paths {
        out.extend(p.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    }
    out.extend([0, 0]);
    out
}

impl Cargo_Impl {
    fn files(&self, list: &Lister) -> windows::core::Result<&[OutFile]> {
        if self.list.get().is_none() {
            let found = list().map_err(|e| windows::core::Error::new(STG_E_READFAULT, e.message))?;
            let _ = self.list.set(found);
        }
        Ok(self.list.get().map(Vec::as_slice).unwrap_or_default())
    }
    fn offers(&self) -> Vec<FORMATETC> {
        let effect = etc(self.formats.effect, TYMED_HGLOBAL);
        match &self.goods {
            Goods::Paths(_) => vec![etc(CF_HDROP.0, TYMED_HGLOBAL), effect],
            Goods::Virtual(..) => vec![etc(self.formats.descriptor, TYMED_HGLOBAL), etc(self.formats.contents, TYMED_ISTREAM), effect],
        }
    }
}

impl IDataObject_Impl for Cargo_Impl {
    fn GetData(&self, f: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        // Safe: COM guarantees a valid pointer here.
        let f = unsafe { f.as_ref() }.ok_or(E_POINTER)?;
        if f.cfFormat == self.formats.effect {
            return Ok(medium(global(&DROPEFFECT_COPY.0.to_le_bytes())?));
        }
        match &self.goods {
            Goods::Paths(p) if f.cfFormat == CF_HDROP.0 => Ok(medium(global(&hdrop(p))?)),
            Goods::Virtual(list, _) if f.cfFormat == self.formats.descriptor => Ok(medium(global(&descriptor(self.files(list)?))?)),
            Goods::Virtual(list, open) if f.cfFormat == self.formats.contents => {
                let n = usize::try_from(f.lindex).unwrap_or(0);
                let file = self.files(list)?.get(n).filter(|f| !f.dir).ok_or(DV_E_LINDEX)?;
                let reader = open(n).map_err(|e| windows::core::Error::new(STG_E_READFAULT, e.message))?;
                let s: IStream = Pipe { reader: Mutex::new(reader), size: file.size, at: Mutex::new(0) }.into();
                Ok(STGMEDIUM { tymed: TYMED_ISTREAM.0 as u32, u: STGMEDIUM_0 { pstm: ManuallyDrop::new(Some(s)) }, pUnkForRelease: ManuallyDrop::new(None) })
            }
            _ => Err(DV_E_FORMATETC.into()),
        }
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT {
        // Safe: as above.
        match unsafe { f.as_ref() } {
            Some(f) if self.offers().iter().any(|o| o.cfFormat == f.cfFormat && o.tymed & f.tymed != 0) => S_OK,
            _ => DV_E_FORMATETC,
        }
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
        if let Some(o) = unsafe { out.as_mut() } {
            o.ptd = std::ptr::null_mut();
        }
        DATA_S_SAMEFORMATETC
    }
    fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn EnumFormatEtc(&self, dir: u32) -> windows::core::Result<IEnumFORMATETC> {
        if dir == DATADIR_GET.0 as u32 { unsafe { SHCreateStdEnumFmtEtc(&self.offers()) } } else { Err(E_NOTIMPL.into()) }
    }
    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> windows::core::Result<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn DUnadvise(&self, _: u32) -> windows::core::Result<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}

impl IDataObjectAsyncCapability_Impl for Cargo_Impl {
    fn SetAsyncMode(&self, _: BOOL) -> windows::core::Result<()> {
        Ok(())
    }
    fn GetAsyncMode(&self) -> windows::core::Result<BOOL> {
        Ok(BOOL(1))
    }
    fn StartOperation(&self, _: Ref<IBindCtx>) -> windows::core::Result<()> {
        self.busy.store(true, Ordering::Release);
        Ok(())
    }
    fn InOperation(&self) -> windows::core::Result<BOOL> {
        Ok(self.busy.load(Ordering::Acquire).into())
    }
    fn EndOperation(&self, _: HRESULT, _: Ref<IBindCtx>, _: u32) -> windows::core::Result<()> {
        self.busy.store(false, Ordering::Release);
        Ok(())
    }
}

/// A read-once stream over a download.
#[implement(IStream)]
struct Pipe {
    reader: Mutex<Box<dyn Read + Send>>,
    size: u64,
    at: Mutex<u64>,
}

impl ISequentialStream_Impl for Pipe_Impl {
    fn Read(&self, out: *mut core::ffi::c_void, want: u32, got: *mut u32) -> HRESULT {
        // Safe: the caller owns a buffer of `want` bytes.
        let buf = unsafe { std::slice::from_raw_parts_mut(out.cast::<u8>(), want as usize) };
        let mut r = self.reader.lock().unwrap_or_else(PoisonError::into_inner);
        let mut n = 0;
        while n < buf.len() {
            match r.read(&mut buf[n..]) {
                Ok(0) => break,
                Ok(k) => n += k,
                // The receiver must see a failure, not a short file.
                Err(_) => return STG_E_READFAULT,
            }
        }
        *self.at.lock().unwrap_or_else(PoisonError::into_inner) += n as u64;
        if let Some(g) = unsafe { got.as_mut() } {
            *g = n as u32;
        }
        if n < buf.len() { S_FALSE } else { S_OK }
    }
    fn Write(&self, _: *const core::ffi::c_void, _: u32, _: *mut u32) -> HRESULT {
        STG_E_ACCESSDENIED
    }
}

impl IStream_Impl for Pipe_Impl {
    fn Seek(&self, by: i64, from: STREAM_SEEK, now: *mut u64) -> windows::core::Result<()> {
        // Receivers ask for the position, and some rewind before the first read.
        let at = *self.at.lock().unwrap_or_else(PoisonError::into_inner);
        let want = match from {
            STREAM_SEEK_SET => by,
            STREAM_SEEK_CUR => at as i64 + by,
            _ => self.size as i64 + by,
        };
        if want != at as i64 {
            return Err(STG_E_INVALIDFUNCTION.into());
        }
        if let Some(n) = unsafe { now.as_mut() } {
            *n = at;
        }
        Ok(())
    }
    fn SetSize(&self, _: u64) -> windows::core::Result<()> {
        Err(STG_E_ACCESSDENIED.into())
    }
    fn CopyTo(&self, to: Ref<IStream>, want: u64, read: *mut u64, written: *mut u64) -> windows::core::Result<()> {
        let to = to.ok()?;
        let mut buf = vec![0u8; 256 * 1024];
        let mut total = 0;
        while total < want {
            let n = (want - total).min(buf.len() as u64) as u32;
            let mut got = 0;
            let hr = self.Read(buf.as_mut_ptr().cast(), n, &mut got);
            hr.ok()?;
            if got == 0 {
                break;
            }
            unsafe { to.Write(buf.as_ptr().cast(), got, None).ok()? };
            total += u64::from(got);
        }
        unsafe {
            if let Some(r) = read.as_mut() {
                *r = total;
            }
            if let Some(w) = written.as_mut() {
                *w = total;
            }
        }
        Ok(())
    }
    fn Commit(&self, _: &STGC) -> windows::core::Result<()> {
        Ok(())
    }
    fn Revert(&self) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> windows::core::Result<()> {
        Err(STG_E_INVALIDFUNCTION.into())
    }
    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> windows::core::Result<()> {
        Err(STG_E_INVALIDFUNCTION.into())
    }
    fn Stat(&self, out: *mut STATSTG, _: &STATFLAG) -> windows::core::Result<()> {
        let out = unsafe { out.as_mut() }.ok_or(E_POINTER)?;
        *out = STATSTG { r#type: STGTY_STREAM.0 as u32, cbSize: self.size, ..Default::default() };
        Ok(())
    }
    fn Clone(&self) -> windows::core::Result<IStream> {
        Err(E_NOTIMPL.into())
    }
}

#[implement(IDropSource)]
struct Hand;

impl IDropSource_Impl for Hand_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        const LEFT: u32 = 1;
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.0 & LEFT == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }
    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

struct Parcel(usize);

/// A drag whose goods wait on their own thread. `start` runs the gesture.
pub struct Prepared {
    parcel: Parcel,
    over: Arc<AtomicBool>,
}

fn prepare(goods: Goods) -> Result<Prepared> {
    let over = Arc::new(AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::channel::<windows::core::Result<Parcel>>();
    let done = over.clone();
    std::thread::Builder::new().name("drag-out".into()).spawn(move || {
        // Safe: the object lives and dies on this thread; others get a proxy.
        unsafe {
            if let Err(e) = OleInitialize(None) {
                let _ = tx.send(Err(e));
                return;
            }
            let busy = Arc::new(AtomicBool::new(false));
            {
                let data: IDataObject = Cargo { goods, formats: formats(), list: OnceLock::new(), busy: busy.clone() }.into();
                let parcel = CoMarshalInterThreadInterfaceInStream(&IDataObject::IID, &data).map(|s| Parcel(s.into_raw() as usize));
                let ok = parcel.is_ok();
                let _ = tx.send(parcel);
                // Explorer goes on reading after the drop; keep answering it.
                let mut msg = MSG::default();
                while ok && (!done.load(Ordering::Acquire) || busy.load(Ordering::Acquire)) {
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    MsgWaitForMultipleObjects(None, false, 20, QS_ALLINPUT);
                }
            }
            OleUninitialize();
        }
    })?;
    let failed = || AppError::internal("Windows could not start the drag.").hint("Use Copy to other side instead.");
    let parcel = rx.recv().map_err(|_| failed())?.map_err(|_| failed())?;
    Ok(Prepared { parcel, over })
}

impl Prepared {
    /// Must be called on the thread that owns the window. Returns when the user
    /// lets go of the mouse button.
    pub fn start(self) {
        // Safe: the pointer came from `into_raw` and is taken back exactly once.
        let result = unsafe {
            let stream = IStream::from_raw(self.parcel.0 as *mut _);
            CoGetInterfaceAndReleaseStream::<_, IDataObject>(&stream).and_then(|data| {
                let hand: IDropSource = Hand.into();
                let mut effect = DROPEFFECT_NONE;
                DoDragDrop(&data, &hand, DROPEFFECT_COPY, &mut effect).ok()
            })
        };
        if let Err(e) = result {
            tracing::warn!(error = %e, "drag to another program failed");
        }
    }
}

impl Drop for Prepared {
    fn drop(&mut self) {
        self.over.store(true, Ordering::Release);
    }
}

pub fn drag_local(paths: &[String]) -> Result<Prepared> {
    prepare(Goods::Paths(paths.iter().map(|p| crate::core::remote::local::native(p).to_string_lossy().into_owned()).collect()))
}

/// `list` is only called once something wants the files, because walking a
/// folder on a server can take a while.
pub fn drag_virtual(list: Lister, open: Reader) -> Result<Prepared> {
    prepare(Goods::Virtual(list, open))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Takes the place of Explorer: reads the list, then each file's stream.
    #[test]
    fn a_receiver_can_read_virtual_files() {
        unsafe {
            OleInitialize(None).unwrap();
            let files = vec![
                OutFile { name: "docs".into(), dir: true, size: 0, mtime: None },
                OutFile { name: "docs\\ü.txt".into(), dir: false, size: 5, mtime: Some(1_767_323_045_000) },
                OutFile { name: "broken".into(), dir: false, size: 5, mtime: None },
            ];
            struct Broken;
            impl Read for Broken {
                fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                    Err(std::io::ErrorKind::ConnectionReset.into())
                }
            }
            let open: Reader = Arc::new(|n| Ok(if n == 1 { Box::new(&b"hello"[..]) as Box<dyn Read + Send> } else { Box::new(Broken) }));
            let data: IDataObject = Cargo { goods: Goods::Virtual(Box::new(move || Ok(files.clone())), open), formats: formats(), list: OnceLock::new(), busy: Arc::default() }.into();
            let f = formats();
            assert_eq!(data.QueryGetData(&etc(CF_HDROP.0, TYMED_HGLOBAL)), DV_E_FORMATETC);
            assert_eq!(data.QueryGetData(&etc(f.contents, TYMED_ISTREAM)), S_OK);

            let m = data.GetData(&etc(f.descriptor, TYMED_HGLOBAL)).unwrap();
            let p = GlobalLock(m.u.hGlobal).cast::<FILEGROUPDESCRIPTORW>();
            assert_eq!((&raw const (*p).cItems).read_unaligned(), 3);
            let d = (&raw const (*p).fgd).cast::<FILEDESCRIPTORW>().add(1).read_unaligned();
            let name = d.cFileName;
            let end = name.iter().position(|c| *c == 0).unwrap();
            assert_eq!(String::from_utf16_lossy(&name[..end]), "docs\\ü.txt");
            assert_eq!({ d.nFileSizeLow }, 5);
            let _ = GlobalUnlock(m.u.hGlobal);

            let mut e = etc(f.contents, TYMED_ISTREAM);
            e.lindex = 1;
            let s = ManuallyDrop::into_inner(data.GetData(&e).unwrap().u.pstm).unwrap();
            let (mut buf, mut got) = ([0u8; 16], 0);
            assert_eq!(s.Read(buf.as_mut_ptr().cast(), 16, Some(&mut got)), S_FALSE);
            assert_eq!(&buf[..got as usize], b"hello");
            e.lindex = 2;
            let s = ManuallyDrop::into_inner(data.GetData(&e).unwrap().u.pstm).unwrap();
            assert_eq!(s.Read(buf.as_mut_ptr().cast(), 16, Some(&mut got)), STG_E_READFAULT, "a failed download must not look complete");
        }
    }
}
