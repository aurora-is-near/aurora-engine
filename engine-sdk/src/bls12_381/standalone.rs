//! # BLS12-381
//!
//! Represents [EIP-2537](https://eips.ethereum.org/EIPS/eip-2537)

use blst::{
    blst_final_exp, blst_fp12, blst_fp12_is_one, blst_fp12_mul, blst_map_to_g1, blst_map_to_g2,
    blst_miller_loop, blst_p1, blst_p1_add_or_double_affine, blst_p1_affine, blst_p1_from_affine,
    blst_p1_to_affine, blst_p2, blst_p2_add_or_double_affine, blst_p2_affine, blst_p2_from_affine,
    blst_p2_to_affine, p1_affines, p2_affines,
};

use super::{
    Bls12381Error, G1_INPUT_ITEM_LENGTH, G2_INPUT_ITEM_LENGTH, PADDED_FP_LENGTH, PADDED_FP2_LENGTH,
    remove_padding,
};
use crate::prelude::Vec;

mod g1;
mod g2;
mod utils;

/// Input length of `g1_mul` operation.
const G1_MUL_INPUT_LENGTH: usize = 160;
/// Input length of `g2_mul` operation.
const G2_INPUT_LENGTH: usize = 288;
/// Scalar length.
const SCALAR_LENGTH: usize = 32;
/// Input length of pairing operation.
const PAIRING_INPUT_LENGTH: usize = 384;
/// Number of bits used in the BLS12-381 curve finite field elements.
const NBITS: usize = 256;

/// Checks the padding and the range of every coordinate of the given points.
///
/// The contract checks the coordinates of all the points before the host function checks the
/// points themselves. The functions below keep that order, so that an input which is invalid
/// in more than one way fails with the same error in the contract and here.
fn check_coordinates(points: &[u8]) -> Result<(), Bls12381Error> {
    for fp in points.as_chunks::<PADDED_FP_LENGTH>().0 {
        remove_padding(fp)?;
    }

    Ok(())
}

/// Returns the error the contract fails with for a pairing input with a point outside the
/// curve or the subgroup: the host function does not tell which point it rejected.
const fn pairing_point_error(err: Bls12381Error) -> Bls12381Error {
    match err {
        Bls12381Error::ElementNotInG1 | Bls12381Error::ElementNotInG2 => {
            Bls12381Error::InvalidFpValue
        }
        err => err,
    }
}

pub fn g1_add(input: &[u8]) -> Result<Vec<u8>, Bls12381Error> {
    check_coordinates(input)?;

    // NB: There is no subgroup check for the G1 addition precompile.
    //
    // We set the subgroup checks here to `false`
    let a_aff = &g1::extract_g1_input(&input[..G1_INPUT_ITEM_LENGTH], false)?;
    let b_aff = &g1::extract_g1_input(&input[G1_INPUT_ITEM_LENGTH..], false)?;

    let mut b = blst_p1::default();
    // SAFETY: b and b_aff are blst values.
    unsafe { blst_p1_from_affine(&raw mut b, b_aff) };

    let mut p = blst_p1::default();
    // SAFETY: p, b and a_aff are blst values.
    unsafe { blst_p1_add_or_double_affine(&raw mut p, &raw const b, a_aff) };

    let mut p_aff = blst_p1_affine::default();
    // SAFETY: p_aff and p are blst values.
    unsafe { blst_p1_to_affine(&raw mut p_aff, &raw const p) };

    Ok(g1::encode_g1_point(&raw const p_aff))
}

pub fn g1_msm(input: &[u8]) -> Result<Vec<u8>, Bls12381Error> {
    for item in input.as_chunks::<G1_MUL_INPUT_LENGTH>().0 {
        check_coordinates(&item[..G1_INPUT_ITEM_LENGTH])?;
    }

    let k = input.len() / G1_MUL_INPUT_LENGTH;
    let mut g1_points: Vec<blst_p1> = Vec::with_capacity(k);
    let mut scalars: Vec<u8> = Vec::with_capacity(k * SCALAR_LENGTH);
    for i in 0..k {
        let slice = &input[i * G1_MUL_INPUT_LENGTH..i * G1_MUL_INPUT_LENGTH + G1_INPUT_ITEM_LENGTH];

        // BLST batch API for p1_affines blows up when you pass it a point at infinity, so we must
        // filter points at infinity (and their corresponding scalars) from the input.
        if slice.iter().all(|i| *i == 0) {
            continue;
        }

        // NB: Scalar multiplications, MSMs and pairings MUST perform a subgroup check.
        //
        // So we set the subgroup_check flag to `true`
        let p0_aff = &g1::extract_g1_input(slice, true)?;

        let mut p0 = blst_p1::default();
        // SAFETY: p0 and p0_aff are blst values.
        unsafe { blst_p1_from_affine(&raw mut p0, p0_aff) };
        g1_points.push(p0);

        scalars.extend_from_slice(
            &utils::extract_scalar_input(
                &input[i * G1_MUL_INPUT_LENGTH + G1_INPUT_ITEM_LENGTH
                    ..i * G1_MUL_INPUT_LENGTH + G1_INPUT_ITEM_LENGTH + SCALAR_LENGTH],
            )?
            .b,
        );
    }

    // return infinity point if all points are infinity
    if g1_points.is_empty() {
        return Ok([0; 128].into());
    }

    let points = p1_affines::from(&g1_points);
    let multiexp = points.mult(&scalars, NBITS);

    let mut multiexp_aff = blst_p1_affine::default();
    // SAFETY: multiexp_aff and multiexp are blst values.
    unsafe { blst_p1_to_affine(&raw mut multiexp_aff, &raw const multiexp) };

    Ok(g1::encode_g1_point(&raw const multiexp_aff))
}

pub fn g2_add(input: &[u8]) -> Result<Vec<u8>, Bls12381Error> {
    check_coordinates(input)?;

    // NB: There is no subgroup check for the G2 addition precompile.
    //
    // So we set the subgroup checks here to `false`
    let a_aff = &g2::extract_g2_input(&input[..G2_INPUT_ITEM_LENGTH], false)?;
    let b_aff = &g2::extract_g2_input(&input[G2_INPUT_ITEM_LENGTH..], false)?;

    let mut b = blst_p2::default();
    // SAFETY: b and b_aff are blst values.
    unsafe { blst_p2_from_affine(&raw mut b, b_aff) };

    let mut p = blst_p2::default();
    // SAFETY: p, b and a_aff are blst values.
    unsafe { blst_p2_add_or_double_affine(&raw mut p, &raw const b, a_aff) };

    let mut p_aff = blst_p2_affine::default();
    // SAFETY: p_aff and p are blst values.
    unsafe { blst_p2_to_affine(&raw mut p_aff, &raw const p) };

    Ok(g2::encode_g2_point(&p_aff))
}

pub fn g2_msm(input: &[u8]) -> Result<Vec<u8>, Bls12381Error> {
    for item in input.as_chunks::<G2_INPUT_LENGTH>().0 {
        check_coordinates(&item[..G2_INPUT_ITEM_LENGTH])?;
    }

    let k = input.len() / G2_INPUT_LENGTH;
    let mut g2_points: Vec<blst_p2> = Vec::with_capacity(k);
    let mut scalars: Vec<u8> = Vec::with_capacity(k * SCALAR_LENGTH);
    for i in 0..k {
        let slice = &input[i * G2_INPUT_LENGTH..i * G2_INPUT_LENGTH + G2_INPUT_ITEM_LENGTH];
        // BLST batch API for p2_affines blows up when you pass it a point at infinity, so we must
        // filter points at infinity (and their corresponding scalars) from the input.
        if slice.iter().all(|i| *i == 0) {
            continue;
        }

        // NB: Scalar multiplications, MSMs and pairings MUST perform a subgroup check.
        //
        // So we set the subgroup_check flag to `true`
        let p0_aff = &g2::extract_g2_input(slice, true)?;

        let mut p0 = blst_p2::default();
        // SAFETY: p0 and p0_aff are blst values.
        unsafe { blst_p2_from_affine(&raw mut p0, p0_aff) };

        g2_points.push(p0);

        scalars.extend_from_slice(
            &utils::extract_scalar_input(
                &input[i * G2_INPUT_LENGTH + G2_INPUT_ITEM_LENGTH
                    ..i * G2_INPUT_LENGTH + G2_INPUT_ITEM_LENGTH + SCALAR_LENGTH],
            )?
            .b,
        );
    }

    // return infinity point if all points are infinity
    if g2_points.is_empty() {
        return Ok([0; 256].into());
    }

    let points = p2_affines::from(&g2_points);
    let multiexp = points.mult(&scalars, NBITS);

    let mut multiexp_aff = blst_p2_affine::default();
    // SAFETY: multiexp_aff and multiexp are blst values.
    unsafe { blst_p2_to_affine(&raw mut multiexp_aff, &raw const multiexp) };

    Ok(g2::encode_g2_point(&multiexp_aff))
}

pub fn map_fp2_to_g2(input: &[u8]) -> Result<Vec<u8>, Bls12381Error> {
    let input_p0_x = remove_padding(&input[..PADDED_FP_LENGTH])?;
    let input_p0_y = remove_padding(&input[PADDED_FP_LENGTH..PADDED_FP2_LENGTH])?;
    let fp2 = g2::decode_fp2(input_p0_x, input_p0_y);

    let mut p = blst_p2::default();
    // SAFETY: p and fp2 are blst values.
    // third argument is unused if null.
    unsafe { blst_map_to_g2(&raw mut p, &raw const fp2, core::ptr::null()) };

    let mut p_aff = blst_p2_affine::default();
    // SAFETY: p_aff and p are blst values.
    unsafe { blst_p2_to_affine(&raw mut p_aff, &raw const p) };

    Ok(g2::encode_g2_point(&p_aff))
}

pub fn map_fp_to_g1(input: &[u8]) -> Result<Vec<u8>, Bls12381Error> {
    let input_p0 = remove_padding(input)?;
    let fp = utils::fp_from_bendian(input_p0);

    let mut p = blst_p1::default();
    // SAFETY: p and fp are blst values.
    // third argument is unused if null.
    unsafe { blst_map_to_g1(&raw mut p, &raw const fp, core::ptr::null()) };

    let mut p_aff = blst_p1_affine::default();
    // SAFETY: p_aff and p are blst values.
    unsafe { blst_p1_to_affine(&raw mut p_aff, &raw const p) };

    Ok(g1::encode_g1_point(&raw const p_aff))
}

pub fn pairing_check(input: &[u8]) -> Result<Vec<u8>, Bls12381Error> {
    check_coordinates(input)?;

    let k = input.len() / PAIRING_INPUT_LENGTH;
    // Accumulator for the fp12 multiplications of the miller loops.
    let mut acc = blst_fp12::default();
    for i in 0..k {
        // NB: Scalar multiplications, MSMs and pairings MUST perform a subgroup check.
        //
        // So we set the subgroup_check flag to `true`
        let p1_aff = &g1::extract_g1_input(
            &input[i * PAIRING_INPUT_LENGTH..i * PAIRING_INPUT_LENGTH + G1_INPUT_ITEM_LENGTH],
            true,
        )
        .map_err(pairing_point_error)?;

        // NB: Scalar multiplications, MSMs and pairings MUST perform a subgroup check.
        //
        // So we set the subgroup_check flag to `true`
        let p2_aff = &g2::extract_g2_input(
            &input[i * PAIRING_INPUT_LENGTH + G1_INPUT_ITEM_LENGTH
                ..i * PAIRING_INPUT_LENGTH + G1_INPUT_ITEM_LENGTH + G2_INPUT_ITEM_LENGTH],
            true,
        )
        .map_err(pairing_point_error)?;

        if i > 0 {
            // After the first slice (i>0) we use cur_ml to store the current
            // miller loop and accumulate with the previous results using a fp12
            // multiplication.
            let mut cur_ml = blst_fp12::default();
            let mut res = blst_fp12::default();
            // SAFETY: res, acc, cur_ml, p1_aff and p2_aff are blst values.
            unsafe {
                blst_miller_loop(&raw mut cur_ml, p2_aff, p1_aff);
                blst_fp12_mul(&raw mut res, &raw const acc, &raw const cur_ml);
            }
            acc = res;
        } else {
            // On the first slice (i==0) there is no previous results and no need
            // to accumulate.
            // SAFETY: acc, p1_aff and p2_aff are blst values.
            unsafe {
                blst_miller_loop(&raw mut acc, p2_aff, p1_aff);
            }
        }
    }

    // SAFETY: ret and acc are blst values.
    let mut ret = blst_fp12::default();
    unsafe {
        blst_final_exp(&raw mut ret, &raw const acc);
    }

    let mut result: u8 = 0;
    // SAFETY: ret is a blst value.
    unsafe {
        if blst_fp12_is_one(&raw const ret) {
            result = 1;
        }
    }
    let mut output = [0u8; 32];
    output[31] = result;
    Ok(output.into())
}

#[cfg(test)]
mod tests {
    use super::{Bls12381Error, g1_add, g1_msm, g2_add, g2_msm, pairing_check};

    /// Generator of G1.
    const G1: &str = "\
        0000000000000000000000000000000017f1d3a73197d7942695638c4fa9ac0fc3688c4f9774b905a14e3a3f171bac586c55e83ff97a1aeffb3af00adb22c6bb\
        0000000000000000000000000000000008b3f481e3aaa0f1a09e30ed741d8ae4fcf5e095d5d00af600db18cb2c04b3edd03cc744a2888ae40caa232946c5e7e1";
    /// Generator of G2.
    const G2: &str = "\
        00000000000000000000000000000000024aa2b2f08f0a91260805272dc51051c6e47ad4fa403b02b4510b647ae3d1770bac0326a805bbefd48056c8c121bdb8\
        0000000000000000000000000000000013e02b6052719f607dacd3a088274f65596bd0d09920b61ab5da61bbdc7f5049334cf11213945d57e5ac7d055d042b7e\
        000000000000000000000000000000000ce5d527727d6e118cc9cdc6da2e351aadfd9baa8cbdd3a76d429a695160d12c923ac9cc3baca289e193548608b82801\
        000000000000000000000000000000000606c4a02ea734cc32acd2b02bc28b99cb3e287e85a763af267492ab572e99ab3f370d275cec1da1aaa9075ff05f79be";
    /// The generator of G1 moved to the isomorphic curve `y^2 = x^3 + 4 * 2^6` as `(4x, 8y)`.
    /// It is not on the G1 curve, but the subgroup check of `blst` alone accepts it.
    const G1_ISOMORPHIC: &str = "\
        0000000000000000000000000000000011c418de19dfaa81b902970e74c3a9b8e03c4eaf8343abd84fa67119785bcef55553a103d1ec6bc0beeec02b6c8c1aeb\
        00000000000000000000000000000000119d803aaa553a586eba37ff1a54fd791ec06da4c77632313877211772c3b326448e3a27b19c5720f153194a362fe9b2";
    /// The generator of G2 moved to the isomorphic curve `y^2 = x^3 + 4 * (1 + i) * 2^6` in the
    /// same way.
    const G2_ISOMORPHIC: &str = "\
        00000000000000000000000000000000092a8acbc23c2a449820149cb71441471b91eb53e900ec0ad1442d91eb8f45dc2eb00c9aa016efbf52015b230486f6e0\
        00000000000000000000000000000000017d77c29d46c9b31560575f56ba370f384960b389f3a02ca1d70f0c8dea5eb8712fc44c3a55756068b4f4157411adf7\
        00000000000000000000000000000000192b737ce76bbcbd84fb7714078ea24f4286fac58b5f64fd34825b67a6f3a6f835d24e65c969144fde9da43045c24007\
        00000000000000000000000000000000163513173bb9bfc74a4aedcb1ac8aff6f579f86f39b60ab9cc73c2b9c2c3d735db0c693c360ced0d9b493aff82fc2345";
    const SCALAR_ONE: &str = "0000000000000000000000000000000000000000000000000000000000000001";

    fn input(parts: &[&str]) -> Vec<u8> {
        hex::decode(parts.concat()).unwrap()
    }

    /// Returns the input with a non-zero byte in the padding of the coordinate at `offset`.
    fn with_wrong_padding(parts: &[&str], offset: usize) -> Vec<u8> {
        let mut input = input(parts);
        input[offset] = 1;
        input
    }

    #[test]
    fn test_msm_rejects_point_outside_curve() {
        assert_eq!(g1_msm(&input(&[G1, SCALAR_ONE])), Ok(input(&[G1])));
        assert_eq!(g2_msm(&input(&[G2, SCALAR_ONE])), Ok(input(&[G2])));

        assert_eq!(
            g1_msm(&input(&[G1_ISOMORPHIC, SCALAR_ONE])),
            Err(Bls12381Error::ElementNotInG1)
        );
        assert_eq!(
            g2_msm(&input(&[G2_ISOMORPHIC, SCALAR_ONE])),
            Err(Bls12381Error::ElementNotInG2)
        );
    }

    #[test]
    fn test_pairing_rejects_point_outside_curve() {
        assert_eq!(pairing_check(&input(&[G1, G2])), Ok([0; 32].to_vec()));

        // The contract reports a point outside the curve or the subgroup as `InvalidFpValue`.
        assert_eq!(
            pairing_check(&input(&[G1_ISOMORPHIC, G2])),
            Err(Bls12381Error::InvalidFpValue)
        );
        assert_eq!(
            pairing_check(&input(&[G1, G2_ISOMORPHIC])),
            Err(Bls12381Error::InvalidFpValue)
        );
    }

    /// The first point is outside the curve and a coordinate of a later point has a wrong
    /// padding. The contract checks all the coordinates first, so it fails with `Padding`.
    #[test]
    fn test_coordinates_are_checked_before_points() {
        let g1_len = G1.len() / 2;
        let g2_len = G2.len() / 2;
        let scalar_len = SCALAR_ONE.len() / 2;

        assert_eq!(
            g1_add(&with_wrong_padding(&[G1_ISOMORPHIC, G1], g1_len)),
            Err(Bls12381Error::Padding)
        );
        assert_eq!(
            g1_msm(&with_wrong_padding(
                &[G1_ISOMORPHIC, SCALAR_ONE, G1, SCALAR_ONE],
                g1_len + scalar_len
            )),
            Err(Bls12381Error::Padding)
        );
        assert_eq!(
            g2_add(&with_wrong_padding(&[G2_ISOMORPHIC, G2], g2_len)),
            Err(Bls12381Error::Padding)
        );
        assert_eq!(
            g2_msm(&with_wrong_padding(
                &[G2_ISOMORPHIC, SCALAR_ONE, G2, SCALAR_ONE],
                g2_len + scalar_len
            )),
            Err(Bls12381Error::Padding)
        );
        assert_eq!(
            pairing_check(&with_wrong_padding(&[G1_ISOMORPHIC, G2], g1_len)),
            Err(Bls12381Error::Padding)
        );
    }
}
