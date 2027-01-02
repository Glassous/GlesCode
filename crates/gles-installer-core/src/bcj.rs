/// 流式 x86 / x86-64 BCJ（Branch/Call/Jump）预处理滤波器。
///
/// 在 Zstd 压缩前将 PE 二进制中相对跳转指令（`0xE8` CALL / `0xE9` JMP）的相对偏移转换为
/// 绝对地址，解压时原位还原，可为原生 `.exe` 带来额外 10%~20% 的压缩率提升，且几乎无解压耗时。
#[derive(Debug, Clone)]
pub struct BcjX86Filter {
    pos: u32,
    prev_mask: u32,
    encode: bool,
    carry: [u8; 4],
    carry_len: usize,
}

const MASK_TO_ALLOWED_STATUS: [bool; 8] = [true, true, true, false, true, false, false, false];
const MASK_TO_BIT_NUMBER: [u8; 8] = [0, 1, 2, 2, 3, 3, 3, 3];

#[inline]
fn test_ms_byte(b: u8) -> bool {
    b == 0x00 || b == 0xFF
}

impl BcjX86Filter {
    pub fn encoder() -> Self {
        Self::new(true)
    }

    pub fn decoder() -> Self {
        Self::new(false)
    }

    fn new(encode: bool) -> Self {
        Self {
            pos: 5,
            prev_mask: 0,
            encode,
            carry: [0; 4],
            carry_len: 0,
        }
    }

    /// 处理一段输入字节流，将已确定的输出写入 `out`（最多保留 4 字节尾迹等待后续块）。
    pub fn process(&mut self, input: &[u8], out: &mut Vec<u8>) {
        if input.is_empty() {
            return;
        }
        let mut work = Vec::with_capacity(self.carry_len + input.len());
        work.extend_from_slice(&self.carry[..self.carry_len]);
        work.extend_from_slice(input);
        self.carry_len = 0;

        let consumed = self.convert_in_place(&mut work);
        out.extend_from_slice(&work[..consumed]);

        let rem = work.len() - consumed;
        debug_assert!(rem <= 4);
        self.carry[..rem].copy_from_slice(&work[consumed..]);
        self.carry_len = rem;
    }

    /// 在文件末尾刷新剩余不足 5 字节的尾迹（原样输出）。
    pub fn finish(&mut self, out: &mut Vec<u8>) {
        if self.carry_len > 0 {
            out.extend_from_slice(&self.carry[..self.carry_len]);
            self.pos = self.pos.wrapping_add(self.carry_len as u32);
            self.carry_len = 0;
        }
    }

    fn convert_in_place(&mut self, data: &mut [u8]) -> usize {
        if data.len() < 5 {
            return 0;
        }
        let limit = data.len() - 4;
        let mut buffer_pos = 0usize;
        let mut prev_pos: isize = -1;
        let mut prev_mask = self.prev_mask;

        while buffer_pos < limit {
            let b = data[buffer_pos];
            if b != 0xE8 && b != 0xE9 {
                buffer_pos += 1;
                continue;
            }
            let offset = (buffer_pos as isize - prev_pos) as usize;
            prev_pos = buffer_pos as isize;
            if offset > 5 {
                prev_mask = 0;
            } else {
                for _ in 0..offset {
                    prev_mask &= 0x77;
                    prev_mask <<= 1;
                }
            }
            let ms_byte = data[buffer_pos + 4];
            if test_ms_byte(ms_byte)
                && MASK_TO_ALLOWED_STATUS[((prev_mask >> 1) & 0x7) as usize]
                && (prev_mask >> 1) < 0x10
            {
                let mut src = u32::from_le_bytes([
                    data[buffer_pos + 1],
                    data[buffer_pos + 2],
                    data[buffer_pos + 3],
                    ms_byte,
                ]);
                let mut dest;
                loop {
                    let ip = self.pos.wrapping_add(buffer_pos as u32);
                    dest = if self.encode {
                        src.wrapping_add(ip)
                    } else {
                        src.wrapping_sub(ip)
                    };
                    if prev_mask == 0 {
                        break;
                    }
                    let idx = MASK_TO_BIT_NUMBER[(prev_mask >> 1) as usize] as u32;
                    let check = (dest >> (24 - idx * 8)) as u8;
                    if !test_ms_byte(check) {
                        break;
                    }
                    src = dest ^ ((1u32 << (32 - idx * 8)).wrapping_sub(1));
                }
                let top = if ((dest >> 24) & 1) != 0 { 0xFF } else { 0x00 };
                let out_val = (dest & 0x00FF_FFFF) | ((top as u32) << 24);
                data[buffer_pos + 1..buffer_pos + 5].copy_from_slice(&out_val.to_le_bytes());
                buffer_pos += 5;
                prev_mask = 0;
            } else {
                buffer_pos += 1;
                prev_mask |= 1;
                if test_ms_byte(ms_byte) {
                    prev_mask |= 0x10;
                }
            }
        }

        let offset = (buffer_pos as isize - prev_pos) as usize;
        if offset > 5 {
            prev_mask = 0;
        } else {
            for _ in 1..offset {
                prev_mask &= 0x77;
                prev_mask <<= 1;
            }
        }
        self.prev_mask = prev_mask;
        self.pos = self.pos.wrapping_add(buffer_pos as u32);
        buffer_pos
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_x86_code() -> Vec<u8> {
        let mut buf = Vec::with_capacity(8192);
        let mut x: u32 = 0x1234_5678;
        for i in 0..1500u32 {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            match i % 7 {
                0 => {
                    // CALL rel32 (forward small offset -> ms_byte = 0x00)
                    buf.push(0xE8);
                    buf.extend_from_slice(&(0x0000_1200u32.wrapping_sub(i * 5)).to_le_bytes());
                }
                1 => {
                    // JMP rel32 (backward small offset -> ms_byte = 0xFF)
                    buf.push(0xE9);
                    buf.extend_from_slice(&((-(i as i32 * 3) - 16) as u32).to_le_bytes());
                }
                2 => {
                    // False positive E8/E9 followed by non-00/FF byte and another E8 right next to it
                    buf.push(0xE8);
                    buf.push(0xE8);
                    buf.push(0x10);
                    buf.push(0x20);
                    buf.push(0x00);
                    buf.push(0xFF);
                }
                _ => {
                    buf.extend_from_slice(&x.to_le_bytes());
                }
            }
        }
        buf
    }

    #[test]
    fn roundtrips_identically_across_arbitrary_chunk_sizes() {
        let original = synthetic_x86_code();

        // Single-shot reference encode
        let mut single_enc = Vec::new();
        let mut enc_ref = BcjX86Filter::encoder();
        enc_ref.process(&original, &mut single_enc);
        enc_ref.finish(&mut single_enc);
        assert_eq!(single_enc.len(), original.len());
        assert_ne!(single_enc, original, "BCJ should transform CALL/JMP offsets");

        for &chunk_size in &[1usize, 2, 3, 4, 5, 7, 13, 64, 509, 4096] {
            let mut enc = BcjX86Filter::encoder();
            let mut encoded = Vec::new();
            for chunk in original.chunks(chunk_size) {
                enc.process(chunk, &mut encoded);
            }
            enc.finish(&mut encoded);
            assert_eq!(
                encoded, single_enc,
                "chunked encode mismatch at chunk_size={chunk_size}"
            );

            let mut dec = BcjX86Filter::decoder();
            let mut decoded = Vec::new();
            for chunk in encoded.chunks(chunk_size) {
                dec.process(chunk, &mut decoded);
            }
            dec.finish(&mut decoded);
            assert_eq!(
                decoded, original,
                "chunked decode mismatch at chunk_size={chunk_size}"
            );
        }
    }
}
