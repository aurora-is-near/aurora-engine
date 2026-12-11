#[cfg(feature = "contract")]
mod contract;
#[cfg(not(feature = "contract"))]
mod standalone;

#[cfg(feature = "contract")]
pub use contract::{g1_add, g1_msm, g2_add, g2_msm, map_fp_to_g1, map_fp2_to_g2, pairing_check};
#[cfg(not(feature = "contract"))]
pub use standalone::{g1_add, g1_msm, g2_add, g2_msm, map_fp_to_g1, map_fp2_to_g2, pairing_check};

/// Finite field element padded input length.
pub const PADDED_FP_LENGTH: usize = 64;
/// Quadratic extension of finite field element input length.
pub const PADDED_FP2_LENGTH: usize = 128;
/// Input length of `g1_mul` operation.
pub const G1_MUL_INPUT_LENGTH: usize = 160;
/// Input length of `g2_mul` operation.
pub const G2_MUL_INPUT_LENGTH: usize = 288;
/// Input length of pairing operation.
pub const PAIRING_INPUT_LENGTH: usize = 384;

/// Length of each element in a g1 operation input.
const G1_INPUT_ITEM_LENGTH: usize = 128;
/// Length of each element in a g2 operation input.
const G2_INPUT_ITEM_LENGTH: usize = 256;
/// Finite field element input length.
const FP_LENGTH: usize = 48;
/// Input elements padding length.
const PADDING_LENGTH: usize = 16;

#[derive(Debug, Eq, PartialEq, Copy, Clone)]
pub enum Bls12381Error {
    Padding,
    UsizeConversion,
    G1InputLength,
    G2InputLength,
    ElementNotInG1,
    ElementNotInG2,
    InvalidFpValue,
    ScalarLength,
}

impl AsRef<&'static str> for Bls12381Error {
    fn as_ref(&self) -> &&'static str {
        match self {
            Self::Padding => &"ERR_BLS12_PADDING",
            Self::UsizeConversion => &"ERR_BLS12_USIZE_CONVERSION",
            Self::G1InputLength => &"ERR_BLS12_G1_INPUT_LENGTH",
            Self::G2InputLength => &"ERR_BLS12_G2_INPUT_LENGTH",
            Self::ElementNotInG1 => &"ERR_BLS12_ELEMENT_NOT_IN_G1",
            Self::ElementNotInG2 => &"ERR_BLS12_ELEMENT_NOT_IN_G2",
            Self::InvalidFpValue => &"ERR_BLS12_FP_VALUE",
            Self::ScalarLength => &"ERR_BLS12_SCALAR_LENGTH",
        }
    }
}

/// Base field modulus in big-endian non-Montgomery form.
const MODULUS_REPR: [u8; FP_LENGTH] = [
    0x1a, 0x01, 0x11, 0xea, 0x39, 0x7f, 0xe6, 0x9a, 0x4b, 0x1b, 0xa7, 0xb6, 0x43, 0x4b, 0xac, 0xd7,
    0x64, 0x77, 0x4b, 0x84, 0xf3, 0x85, 0x12, 0xbf, 0x67, 0x30, 0xd2, 0xa0, 0xf6, 0xb0, 0xf6, 0x24,
    0x1e, 0xab, 0xff, 0xfe, 0xb1, 0x53, 0xff, 0xff, 0xb9, 0xfe, 0xff, 0xff, 0xff, 0xff, 0xaa, 0xab,
];

/// Checks if the input is a valid big-endian representation of a field element.
fn is_valid_be(input: &[u8; FP_LENGTH]) -> bool {
    for (i, modul) in input.iter().zip(MODULUS_REPR.iter()) {
        match i.cmp(modul) {
            core::cmp::Ordering::Greater => return false,
            core::cmp::Ordering::Less => return true,
            core::cmp::Ordering::Equal => {}
        }
    }
    // false if matching the modulus
    false
}

/// Removes zeros with which the precompile inputs are left padded to 64 bytes
/// and checks that the rest is a canonical field element.
// Not inlined: the contract calls it for every coordinate, and a copy of the range check
// at each call site costs about 1.5 KB of WASM.
#[inline(never)]
pub fn remove_padding(input: &[u8]) -> Result<&[u8; FP_LENGTH], Bls12381Error> {
    if input.len() != PADDED_FP_LENGTH {
        return Err(Bls12381Error::Padding);
    }
    // Check is prefix contains only zero elements. As it's known size
    // 16 bytes for efficiency we validate it via slice with zero elements
    if input[..PADDING_LENGTH] != [0u8; PADDING_LENGTH] {
        return Err(Bls12381Error::Padding);
    }
    // SAFETY: we checked PADDED_FP_LENGTH
    let fp = input[PADDING_LENGTH..]
        .try_into()
        .map_err(|_| Bls12381Error::Padding)?;
    // The NEAR host functions read the three top bits of a point's first byte as
    // flags: `0x40` followed by zeros is the point at infinity. A canonical field
    // element is below `2^381`, so it never sets them.
    if !is_valid_be(fp) {
        return Err(Bls12381Error::InvalidFpValue);
    }

    Ok(fp)
}

#[cfg(test)]
mod tests {
    use super::{Bls12381Error, FP_LENGTH, MODULUS_REPR, PADDED_FP_LENGTH, remove_padding};

    fn padded(fp: &[u8; FP_LENGTH]) -> [u8; PADDED_FP_LENGTH] {
        let mut input = [0; PADDED_FP_LENGTH];
        input[PADDED_FP_LENGTH - FP_LENGTH..].copy_from_slice(fp);
        input
    }

    #[test]
    fn test_remove_padding_accepts_canonical_fp() {
        let zero = [0; FP_LENGTH];
        assert_eq!(remove_padding(&padded(&zero)), Ok(&zero));

        let mut max = MODULUS_REPR;
        max[FP_LENGTH - 1] -= 1;
        assert_eq!(remove_padding(&padded(&max)), Ok(&max));
    }

    #[test]
    fn test_remove_padding_rejects_non_canonical_fp() {
        let mut above_modulus = MODULUS_REPR;
        above_modulus[FP_LENGTH - 1] += 1;
        // `0x40` followed by zeros is the point at infinity for the NEAR host functions.
        let mut infinity_flag = [0; FP_LENGTH];
        infinity_flag[0] = 0x40;

        for fp in [
            MODULUS_REPR,
            above_modulus,
            infinity_flag,
            [0xff; FP_LENGTH],
        ] {
            assert_eq!(
                remove_padding(&padded(&fp)),
                Err(Bls12381Error::InvalidFpValue)
            );
        }
    }
}
