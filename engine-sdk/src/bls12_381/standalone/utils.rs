use crate::bls12_381::standalone::SCALAR_LENGTH;
use crate::bls12_381::{Bls12381Error, PADDED_FP_LENGTH, PADDING_LENGTH};
use blst::{
    blst_bendian_from_fp, blst_fp, blst_fp_from_bendian, blst_scalar, blst_scalar_from_bendian,
};

/// BLS Encodes a single finite field element into byte slice with padding.
///
/// ## SAFETY
/// output must be exactly `PADDED_FP_LENGTH` bytes long.
pub fn fp_to_bytes(out: &mut [u8], input: *const blst_fp) {
    if out.len() != PADDED_FP_LENGTH {
        return;
    }
    let (padding, rest) = out.split_at_mut(PADDING_LENGTH);
    padding.fill(0);
    unsafe { blst_bendian_from_fp(rest.as_mut_ptr(), input) };
}

/// Converts a big-endian field element into a `blst_fp`.
///
/// The input has to be a canonical field element: `remove_padding` checks it and returns the
/// bytes this function takes.
pub fn fp_from_bendian(input: &[u8; 48]) -> blst_fp {
    let mut fp = blst_fp::default();
    // SAFETY: input has a fixed length, and fp is a blst value.
    unsafe { blst_fp_from_bendian(&raw mut fp, input.as_ptr()) };
    fp
}

/// Extracts a scalar from a 32 byte slice representation, decoding the input as a big endian
/// unsigned integer. If the input is not exactly 32 bytes long, an error is returned.
///
/// From [EIP-2537](https://eips.ethereum.org/EIPS/eip-2537):
/// * A scalar for the multiplication operation is encoded as 32 bytes by performing `BigEndian`
///   encoding of the corresponding (unsigned) integer.
///
/// We do not check that the scalar is a canonical Fr element, because the EIP specifies:
/// * The corresponding integer is not required to be less than or equal than main subgroup order
///   `q`.
pub fn extract_scalar_input(input: &[u8]) -> Result<blst_scalar, Bls12381Error> {
    if input.len() != SCALAR_LENGTH {
        return Err(Bls12381Error::ScalarLength);
    }

    let mut out = blst_scalar::default();
    // SAFETY: input length is checked previously, out is a blst value.
    unsafe {
        // NOTE: we do not use `blst_scalar_fr_check` here because, from EIP-2537:
        //
        // * The corresponding integer is not required to be less than or equal than main subgroup
        // order `q`.
        blst_scalar_from_bendian(&raw mut out, input.as_ptr());
    };

    Ok(out)
}
