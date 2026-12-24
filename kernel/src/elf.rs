//! Loads static ELF programs. The file is untrusted: every number is checked
//! before it is used.

use crate::mem::space::{Space, USER_END, USER_MIN};
use crate::mem::{phys_to_virt, PAGE};
use vos_abi::Error;

const LOAD: u32 = 1;
const EXEC: u32 = 1;
const WRITE: u32 = 2;

fn bytes<const N: usize>(f: &[u8], at: usize) -> Result<[u8; N], Error> {
    at.checked_add(N)
        .and_then(|end| f.get(at..end))
        .and_then(|s| s.try_into().ok())
        .ok_or(Error::BadProgram)
}

fn u16_at(f: &[u8], at: usize) -> Result<u16, Error> {
    bytes(f, at).map(u16::from_le_bytes)
}

fn u32_at(f: &[u8], at: usize) -> Result<u32, Error> {
    bytes(f, at).map(u32::from_le_bytes)
}

fn u64_at(f: &[u8], at: usize) -> Result<u64, Error> {
    bytes(f, at).map(u64::from_le_bytes)
}

/// Load `file` into `space` and return its entry point.
pub fn load(file: &[u8], space: &mut Space) -> Result<u64, Error> {
    const BAD: Error = Error::BadProgram;
    // 64-bit little-endian, fixed-address executable, x86-64.
    if bytes::<6>(file, 0)? != *b"\x7fELF\x02\x01" || u16_at(file, 16)? != 2 || u16_at(file, 18)? != 62 {
        return Err(BAD);
    }
    let entry = u64_at(file, 24)?;
    let table = usize::try_from(u64_at(file, 32)?).map_err(|_| BAD)?;
    let (size, count) = (u16_at(file, 54)? as usize, u16_at(file, 56)? as usize);
    if size != 56 || count > 16 {
        return Err(BAD);
    }

    let mut entry_ok = false;
    for i in 0..count {
        let h = table.checked_add(i * size).ok_or(BAD)?;
        if u32_at(file, h)? != LOAD {
            continue;
        }
        let flags = u32_at(file, h + 4)?;
        let offset = u64_at(file, h + 8)?;
        let va = u64_at(file, h + 16)?;
        let file_size = u64_at(file, h + 32)?;
        let mem_size = u64_at(file, h + 40)?;

        let end = va.checked_add(mem_size).ok_or(BAD)?;
        if va < USER_MIN || end > USER_END || file_size > mem_size {
            return Err(BAD);
        }
        if flags & WRITE != 0 && flags & EXEC != 0 {
            return Err(BAD);
        }
        let from = usize::try_from(offset).map_err(|_| BAD)?;
        let to = from.checked_add(file_size as usize).ok_or(BAD)?;
        let data = file.get(from..to).ok_or(BAD)?;
        entry_ok |= flags & EXEC != 0 && (va..end).contains(&entry);

        let mut page = va & !(PAGE - 1);
        while page < end {
            // Fails if two segments share a page, which would mix permissions.
            let pa = space.map(page, flags & WRITE != 0, flags & EXEC != 0)?;
            // The part of this page that comes from the file.
            let a = page.max(va);
            let b = (page + PAGE).min(va + file_size);
            if a < b {
                let src = &data[(a - va) as usize..(b - va) as usize];
                let dst = phys_to_virt(pa + (a - page)) as *mut u8;
                unsafe { core::ptr::copy_nonoverlapping(src.as_ptr(), dst, src.len()) };
            }
            page += PAGE;
        }
    }
    if entry_ok {
        Ok(entry)
    } else {
        Err(BAD)
    }
}
