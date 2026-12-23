//! The Sec-MS-GEC token Edge's speech socket asks for: a SHA-256 resumed from a
//! fixed mid-state plus Microsoft's CS64 checksum, of the time (Windows file
//! time, rounded down to 5 minutes) and the client token.
//!
//! Ported from `edgeToken.js` in the two extensions (itself from edge-tts 7.3.1).
//! `tests/parity` holds that file's output, so a change there shows up here.

const TRUSTED_CLIENT_TOKEN: &str = "6A5AA1D4EAFF4E9FB37E23D68491D6F4";
const GEC_VERSION: &str = "2-143.0.3650.75";
const WSS_URL: &str =
    "wss://speech.platform.bing.com/consumer/speech/synthesize/readaloud/edge/v1";

const SHA256_INITIAL: [u32; 8] = [
    0x6A09_E667, 0xBB67_AE85, 0x3C6E_F372, 0xA54F_F53A, 0x510E_527F, 0x9B05_688C, 0x1F83_D9AB, 0x5BE0_CD19,
];
/// State and schedule after the token's first 56 bytes, which never change.
const SHA256_STATE: [u32; 8] = [
    0xFD9F_BEA2, 0x9124_3CE7, 0xBE49_9094, 0xCD2E_1E0A, 0x6C00_6F49, 0x04BD_35AB, 0xFEB0_A7E4, 0x03EF_FBD2,
];
const SHA256_SCHEDULE: [u32; 14] = [
    0xEB24_BF9E, 0x1558_691F, 0xA0C0_9EE2, 0x0CFA_32BA, 0xA622_EE8C, 0xD1DD_9491, 0xC0DD_25A0,
    0xF9E7_0AB6, 0xF0C3_1573, 0x7058_CE4E, 0x7188_E606, 0x00E5_AB33, 0xD258_B060, 0x7276_6564,
];
const SHA256_K: [u32; 64] = [
    0x428A_2F98, 0x7137_4491, 0xB5C0_FBCF, 0xE9B5_DBA5, 0x3956_C25B, 0x59F1_11F1, 0x923F_82A4, 0xAB1C_5ED5,
    0xD807_AA98, 0x1283_5B01, 0x2431_85BE, 0x550C_7DC3, 0x72BE_5D74, 0x80DE_B1FE, 0x9BDC_06A7, 0xC19B_F174,
    0xE49B_69C1, 0xEFBE_4786, 0x0FC1_9DC6, 0x240C_A1CC, 0x2DE9_2C6F, 0x4A74_84AA, 0x5CB0_A9DC, 0x76F9_88DA,
    0x983E_5152, 0xA831_C66D, 0xB003_27C8, 0xBF59_7FC7, 0xC6E0_0BF3, 0xD5A7_9147, 0x06CA_6351, 0x1429_2967,
    0x27B7_0A85, 0x2E1B_2138, 0x4D2C_6DFC, 0x5338_0D13, 0x650A_7354, 0x766A_0ABB, 0x81C2_C92E, 0x9272_2C85,
    0xA2BF_E8A1, 0xA81A_664B, 0xC24B_8B70, 0xC76C_51A3, 0xD192_E819, 0xD699_0624, 0xF40E_3585, 0x106A_A070,
    0x19A4_C116, 0x1E37_6C08, 0x2748_774C, 0x34B0_BCB5, 0x391C_0CB3, 0x4ED8_AA4A, 0x5B9C_CA4F, 0x682E_6FF3,
    0x748F_82EE, 0x78A5_636F, 0x84C8_7814, 0x8CC7_0208, 0x90BE_FFFA, 0xA450_6CEB, 0xBEF9_A3F7, 0xC671_78F2,
];
const SHA256_ADJUSTMENT: u32 = 0xC9DC_06A7;
const SIGMA0_ADJUSTMENT: u32 = 0x059C_0B80;
const SIGMA1_ADJUSTMENT: u32 = 0x000B_92C0;

const CS64_COEFFICIENTS: [(u32, u32); 14] = [
    (0xE82E_91B1, 0xB327_00D0), (0x44DE_24C6, 0x88DF_F51D), (0x3BEB_65BC, 0x2951_4038),
    (0xC89C_5933, 0xB328_CBDF), (0x8D1E_C211, 0xD405_B4D5), (0x314E_F5D5, 0x26E5_5F3C),
    (0xE924_91B1, 0x6078_01C6), (0xF0A5_B9D5, 0x82B2_C1FB), (0x0606_4CF3, 0xFA51_A3DA),
    (0xDA79_FA60, 0x207C_C464), (0xBED2_0560, 0x3C3C_74F3), (0x89F9_C9F8, 0xD2D1_4B61),
    (0x35FA_38C6, 0xBB04_A2C1), (0xCB49_E3C6, 0xC562_6167),
];
const CS64_FACTOR: u32 = 0x8289_3933;
const CS64_ADJUSTMENT0: u32 = 0xF2F9_0B1A;
const CS64_ADJUSTMENT1: u32 = 0x0B1A_0000;

fn sigma0(x: u32) -> u32 {
    x.rotate_right(7) ^ x.rotate_right(18) ^ (x >> 3)
}

fn sigma1(x: u32) -> u32 {
    x.rotate_right(17) ^ x.rotate_right(19) ^ (x >> 10)
}

fn rounds(state: [u32; 8], w: &[u32; 64], first: usize) -> [u32; 8] {
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
    for i in first..64 {
        // Resuming at round 14 of the first block, its constant is the adjusted one.
        let k = if first == 14 && i == 14 { SHA256_ADJUSTMENT } else { SHA256_K[i] };
        let t1 = h
            .wrapping_add(e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25))
            .wrapping_add(g ^ (e & (f ^ g)))
            .wrapping_add(k)
            .wrapping_add(w[i]);
        let t2 = (a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22))
            .wrapping_add((a & b) | (c & (a | b)));
        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }
    [a, b, c, d, e, f, g, h]
}

fn expand(w: &mut [u32; 64], first: usize) {
    for i in first..64 {
        w[i] = sigma1(w[i - 2])
            .wrapping_add(w[i - 7])
            .wrapping_add(sigma0(w[i - 15]))
            .wrapping_add(w[i - 16]);
    }
}

/// State after the first block, whose words 14 and 15 are the token's first 7 bytes.
fn sha_init(head: &[u8]) -> [u32; 8] {
    let mut w = [0u32; 64];
    w[14] = u32::from_be_bytes([0, head[0], head[1], head[2]]);
    w[15] = u32::from_be_bytes([head[3], head[4], head[5], head[6]]);
    for i in 16..30 {
        let mut v = SHA256_SCHEDULE[i - 16];
        let s1 = sigma1(w[i - 2]);
        v = v.wrapping_add(if i == 16 { s1 ^ SIGMA1_ADJUSTMENT } else { s1 });
        if i - 7 >= 14 {
            v = v.wrapping_add(w[i - 7]);
        }
        if i - 15 >= 14 {
            let s0 = sigma0(w[i - 15]);
            v = v.wrapping_add(if i == 29 { s0 ^ SIGMA0_ADJUSTMENT } else { s0 });
        }
        w[i] = v;
    }
    w[30] = sigma1(w[28])
        .wrapping_add(w[23])
        .wrapping_add(sigma0(w[15]))
        .wrapping_add(w[14])
        .wrapping_add(SHA256_ADJUSTMENT)
        .wrapping_sub(SHA256_K[14]);
    expand(&mut w, 31);
    let working = rounds(SHA256_STATE, &w, 14);
    std::array::from_fn(|i| SHA256_INITIAL[i].wrapping_add(working[i]))
}

fn sha_digest(data: &[u8]) -> [u8; 32] {
    let length = 57 + data.len();
    let mut padded = data[7..].to_vec();
    padded.push(0x80);
    while !(padded.len() + 8).is_multiple_of(64) {
        padded.push(0);
    }
    padded.extend_from_slice(&(length as u64 * 8).to_be_bytes());
    let mut state = sha_init(&data[..7]);
    for block in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (word, bytes) in w.iter_mut().zip(block.chunks_exact(4)) {
            *word = u32::from_be_bytes(bytes.try_into().unwrap());
        }
        expand(&mut w, 16);
        let working = rounds(state, &w, 0);
        for (s, x) in state.iter_mut().zip(working) {
            *s = s.wrapping_add(x);
        }
    }
    let mut digest = [0; 32];
    for (out, word) in digest.chunks_exact_mut(4).zip(state) {
        out.copy_from_slice(&word.to_be_bytes());
    }
    digest
}

fn cs64_digest(data: &[u8], digest: &[u8; 32]) -> [u32; 2] {
    let mix = |x: u32, by: u32| x.rotate_left(16).wrapping_mul(by);
    let key_a = u32::from_le_bytes(digest[0..4].try_into().unwrap()) | 1;
    let key_b = u32::from_le_bytes(digest[4..8].try_into().unwrap()) | 1;
    let factors = [key_a.wrapping_mul(CS64_FACTOR), key_b.wrapping_mul(CS64_FACTOR)];
    let mut terms: Vec<(u32, u32)> = CS64_COEFFICIENTS
        .iter()
        .enumerate()
        .map(|(i, (coefficient, offset))| (coefficient.wrapping_mul(factors[i % 2]), *offset))
        .collect();

    // Little-endian words of a zero byte and the data, padded to an even count.
    let mut bytes = vec![0u8];
    bytes.extend_from_slice(data);
    bytes.resize(bytes.len().next_multiple_of(8), 0);
    for (i, word) in bytes.chunks_exact(4).enumerate() {
        let word = u32::from_le_bytes(word.try_into().unwrap());
        let (key, by) = if i % 2 == 0 { (key_a, 0xEF05_69FB) } else { (key_b, 0xC317_13DB) };
        let mut term = word.wrapping_mul(key);
        let mut offset = mix(word, by);
        if i == 0 {
            term = term.wrapping_add(CS64_ADJUSTMENT0.wrapping_mul(factors[0]));
            offset = offset.wrapping_add(CS64_ADJUSTMENT1);
        }
        terms.push((term, offset));
    }

    let (mut swap_acc, mut swap_last, mut state, mut acc) = (0u32, 0u32, 0u32, 0u32);
    for pair in terms.chunks_exact(2) {
        let ((x, x_offset), (y, y_offset)) = (pair[0], pair[1]);
        let q = mix(x_offset.wrapping_add(x), 0x76F5_0F34);
        swap_acc = swap_acc.wrapping_add(mix(q, 0xC3EF_EA97)).wrapping_add(q);
        let q = mix(y_offset.wrapping_add(y), 0x1881_CE3C);
        swap_last = mix(q, 0x35BD_1EC9).wrapping_add(q);
        swap_acc = swap_acc.wrapping_add(swap_last);

        state = state.wrapping_mul(key_a).wrapping_add(x);
        for by in [0xCF98_B111, 0x8708_5B9F, 0x12CE_B96D, 0x257E_1D83] {
            state = mix(state, by);
        }
        acc = acc.wrapping_add(state);
        let mut t = state.wrapping_mul(key_b).wrapping_add(y);
        for by in [0xA274_16F5, 0xD383_96FF, 0x7C93_2B89, 0xBFA4_9F69] {
            t = mix(t, by);
        }
        state = t;
        acc = acc.wrapping_add(state);
    }
    [swap_last ^ state, swap_acc ^ acc]
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

/// The Sec-MS-GEC value for a time in seconds since 1970.
pub fn sec_ms_gec(unix_seconds: u64) -> String {
    let seconds = unix_seconds + 11_644_473_600;
    let ticks = (seconds - seconds % 300) * 10_000_000;
    let data = format!("{ticks}{TRUSTED_CLIENT_TOKEN}").into_bytes();
    let digest = sha_digest(&data);
    let [lo, hi] = cs64_digest(&data, &digest);
    let mut cs64 = lo.to_le_bytes().to_vec();
    cs64.extend_from_slice(&hi.to_le_bytes());
    format!("{}-{}", hex(&cs64), hex(&digest))
}

/// The full socket address for one connection.
pub fn synth_url(unix_seconds: u64, connection_id: &str) -> String {
    format!(
        "{WSS_URL}?TrustedClientToken={TRUSTED_CLIENT_TOKEN}&ConnectionId={connection_id}\
         &Sec-MS-GEC={}&Sec-MS-GEC-Version={GEC_VERSION}",
        sec_ms_gec(unix_seconds)
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn matches_the_extensions() {
        let cases: Vec<(u64, String)> =
            serde_json::from_str(include_str!("../tests/parity/token.json")).unwrap();
        assert!(cases.len() > 10);
        for (seconds, token) in cases {
            assert_eq!(super::sec_ms_gec(seconds), token, "at {seconds}");
        }
    }
}
