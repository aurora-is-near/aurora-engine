//! Validation of the `alt_bn128` precompile input in the contract.
//!
//! The NEAR host functions abort the whole receipt on an invalid point, while a precompile must
//! fail only its own call. The contract therefore checks the points before it calls the host. A
//! curve library adds about 60 KB of WASM for these checks, so this module has only the field and
//! curve arithmetic that they need.
//!
//! An element of the base field is kept in the Montgomery form with `R = 2^261`, as nine 29-bit
//! limbs. A product of two limbs is below `2^58`, so a whole column of a product is summed in a
//! `u64` without carries. Every value is fully reduced, so equal elements have equal limbs.
//!
//! The limbs are computed with wrapping operations. The bounds given next to them rule an
//! overflow out, and the overflow checks of the release profile would cost gas on every limb.

use super::{Bn254Error, FQ_LEN, FQ2_LEN};

const LIMBS: usize = 9;
const LIMB_BITS: u32 = 29;
const LIMB_MASK: u64 = (1 << LIMB_BITS) - 1;

/// The modulus `p` of the base field.
const MODULUS: [u32; LIMBS] = [
    0x187c_fd47,
    0x0104_60b6,
    0x1c72_a34f,
    0x02d5_22d0,
    0x1585_d978,
    0x02db_40c0,
    0x00a6_e141,
    0x0e5c_2634,
    0x0030_644e,
];

/// `-1 / p mod 2^29`.
const INV: u64 = 0x0486_6389;

/// `R^2 mod p`. A multiplication by it converts a value to the Montgomery form.
const R2: Fq = Fq([
    0x059b_ac10,
    0x0d15_03a3,
    0x0180_16b8,
    0x10ab_0ca8,
    0x0263_2639,
    0x02c0_169f,
    0x169b_fd53,
    0x1186_9d4c,
    0x002a_11a6,
]);

const ONE: Fq = Fq([
    0x157c_cc21,
    0x141c_2758,
    0x1852_30d3,
    0x014c_0419,
    0x0aa3_6fb9,
    0x1d42_40ce,
    0x11d5_4c07,
    0x052a_c7a8,
    0x000d_c836,
]);

/// The coefficient `b = 3` of the curve.
const B: Fq = Fq([
    0x0076_6463,
    0x1c54_760a,
    0x08f6_927a,
    0x03e4_0c4d,
    0x1fea_4f2b,
    0x17c6_c26a,
    0x157f_e417,
    0x0f80_56f9,
    0x0029_58a2,
]);

/// The coefficient `b = 3 / (9 + u)` of the twist.
const TWIST_B: Fq2 = Fq2 {
    c0: Fq([
        0x0b48_9658,
        0x00cf_d255,
        0x0fdb_9a77,
        0x02ce_89f7,
        0x0033_a0d4,
        0x1a76_8545,
        0x06ee_3ddc,
        0x106a_7dc1,
        0x0019_316b,
    ]),
    c1: Fq([
        0x1b9f_ece0,
        0x07ec_ccd1,
        0x1069_f1c7,
        0x0cdf_64f3,
        0x0154_cbe1,
        0x0dd2_2ac0,
        0x06eb_a4e8,
        0x1929_a235,
        0x0028_3739,
    ]),
};

/// `(9 + u)^((p - 1) / 3)`, the factor of `x` in the endomorphism `ψ`.
const PSI_X: Fq2 = Fq2 {
    c0: Fq([
        0x04a5_9190,
        0x06f5_04d9,
        0x0bf8_70bb,
        0x171f_fd5c,
        0x1ac4_d17d,
        0x04be_36d5,
        0x0bce_ec27,
        0x1a83_a513,
        0x0024_92b3,
    ]),
    c1: Fq([
        0x1114_2ef1,
        0x0b31_acc7,
        0x1d58_18bc,
        0x180a_fc17,
        0x1a63_177e,
        0x1576_5b3b,
        0x118f_742e,
        0x063a_509a,
        0x0013_5e4e,
    ]),
};

/// `(9 + u)^((p - 1) / 2)`, the factor of `y` in the endomorphism `ψ`.
const PSI_Y: Fq2 = Fq2 {
    c0: Fq([
        0x1b1f_0678,
        0x0373_fb06,
        0x1317_0fbd,
        0x185d_74b7,
        0x0241_131f,
        0x16e1_8435,
        0x1ef3_b6ce,
        0x01f0_6f02,
        0x001d_46bd,
    ]),
    c1: Fq([
        0x19a6_47d5,
        0x19fd_efab,
        0x1d92_5d1a,
        0x0d1f_6c5f,
        0x08ac_6cc5,
        0x1fa5_621a,
        0x134f_06fe,
        0x09a7_2816,
        0x0015_871d,
    ]),
};

/// The seed `x` of the curve.
const SEED: i64 = 4_965_661_367_192_848_881;

/// Width-three non-adjacent form of the seed. Its top digit is 1. Precomputing `[3]P` lets the
/// multiplication use 17 point additions in the main loop, down from 27 with binary digits.
const SEED_DIGITS: [i8; 63] = {
    let mut digits = [0; 63];
    let mut remaining = SEED;
    let mut bit = 0;
    while remaining != 0 {
        let digit = match remaining & 7 {
            1 => 1,
            3 => 3,
            5 => -3,
            7 => -1,
            _ => 0,
        };
        digits[bit] = digit;
        remaining = (remaining - digit as i64) >> 1;
        bit += 1;
    }
    assert!(digits[digits.len() - 1] == 1);
    digits
};

/// Returns the lowest limb of a wide value.
#[inline]
const fn low_limb(wide: u64) -> u32 {
    (wide & LIMB_MASK) as u32
}

/// Multiplies two limbs. The product is below `2^58`.
#[inline]
fn product(a: u32, b: u32) -> u64 {
    u64::from(a).wrapping_mul(u64::from(b))
}

/// Adds two values. A carry out of the top limb is dropped.
#[inline]
fn add_limbs(a: &[u32; LIMBS], b: &[u32; LIMBS]) -> [u32; LIMBS] {
    let mut sum = [0; LIMBS];
    let mut carry = 0;

    for ((limb, a), b) in sum.iter_mut().zip(a).zip(b) {
        let wide = u64::from(*a)
            .wrapping_add(u64::from(*b))
            .wrapping_add(carry);
        *limb = low_limb(wide);
        carry = wide >> LIMB_BITS;
    }

    sum
}

/// Subtracts `b` from `a`. Returns the difference modulo `2^261` and whether `a` is below `b`.
#[inline]
fn sub_limbs(a: &[u32; LIMBS], b: &[u32; LIMBS]) -> ([u32; LIMBS], bool) {
    let mut difference = [0; LIMBS];
    let mut borrow = 0;

    for ((limb, a), b) in difference.iter_mut().zip(a).zip(b) {
        // A negative difference wraps around, which sets the top bit.
        let wide = u64::from(*a)
            .wrapping_sub(u64::from(*b))
            .wrapping_sub(borrow);
        *limb = low_limb(wide);
        borrow = wide >> (u64::BITS - 1);
    }

    (difference, borrow != 0)
}

/// An element of the base field in the Montgomery form.
///
/// `#[inline(never)]` keeps one copy of each operation. That saves about 2 KB of WASM and costs
/// about 1% of the gas of the subgroup check.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Fq([u32; LIMBS]);

impl Fq {
    const ZERO: Self = Self([0; LIMBS]);

    fn is_zero(&self) -> bool {
        *self == Self::ZERO
    }

    /// Reads a big-endian value. Returns `None` if it is not below the modulus.
    fn from_be_bytes(bytes: &[u8; FQ_LEN]) -> Option<Self> {
        let mut limbs = [0; LIMBS];
        let mut index = 0;
        let mut accumulator = 0;
        let mut bits = 0;

        for byte in bytes.iter().rev() {
            accumulator |= u64::from(*byte) << bits;
            bits += u8::BITS;
            if bits >= LIMB_BITS {
                limbs[index] = low_limb(accumulator);
                index += 1;
                accumulator >>= LIMB_BITS;
                bits -= LIMB_BITS;
            }
        }
        limbs[index] = low_limb(accumulator);

        // Compares the limbs from the most significant one.
        limbs
            .iter()
            .rev()
            .lt(MODULUS.iter().rev())
            .then(|| Self(limbs).mul(&R2))
    }

    /// Reduces a value below `2p`.
    #[inline]
    fn reduce(limbs: [u32; LIMBS]) -> Self {
        // Montgomery products are usually below p. The top limb alone usually proves it.
        if limbs[LIMBS - 1] < MODULUS[LIMBS - 1] {
            return Self(limbs);
        }

        let (difference, is_below_modulus) = sub_limbs(&limbs, &MODULUS);
        Self(if is_below_modulus { limbs } else { difference })
    }

    #[inline(never)]
    fn add(&self, other: &Self) -> Self {
        Self::reduce(add_limbs(&self.0, &other.0))
    }

    #[inline(never)]
    fn sub(&self, other: &Self) -> Self {
        let (difference, is_negative) = sub_limbs(&self.0, &other.0);

        // The carry out of the top limb cancels the borrow.
        Self(if is_negative {
            add_limbs(&difference, &MODULUS)
        } else {
            difference
        })
    }

    fn double(&self) -> Self {
        self.add(self)
    }

    fn neg(&self) -> Self {
        Self::ZERO.sub(self)
    }

    /// The Montgomery multiplication: `a * b / R mod p`.
    ///
    /// The products are summed column by column. A column has at most 18 products below `2^58`
    /// and the carry of the previous column, which is below `2^35`, so its sum is below `2^63`.
    /// The result is below `2p`, because `p` is below `R / 2^7`.
    #[inline(never)]
    #[allow(clippy::needless_range_loop)]
    fn mul(&self, other: &Self) -> Self {
        let (a, b) = (&self.0, &other.0);
        let mut quotient = [0; LIMBS];
        let mut result = [0; LIMBS];
        let mut column = 0u64;

        for i in 0..LIMBS {
            for j in 0..i {
                column = column
                    .wrapping_add(product(a[j], b[i - j]))
                    .wrapping_add(product(quotient[j], MODULUS[i - j]));
            }
            column = column.wrapping_add(product(a[i], b[0]));
            // Makes the column a multiple of `2^29`.
            quotient[i] = low_limb(u64::from(low_limb(column)).wrapping_mul(INV));
            column = column.wrapping_add(product(quotient[i], MODULUS[0])) >> LIMB_BITS;
        }

        for i in LIMBS..2 * LIMBS - 1 {
            for j in i + 1 - LIMBS..LIMBS {
                column = column
                    .wrapping_add(product(a[j], b[i - j]))
                    .wrapping_add(product(quotient[j], MODULUS[i - j]));
            }
            result[i - LIMBS] = low_limb(column);
            column >>= LIMB_BITS;
        }

        result[LIMBS - 1] = low_limb(column);

        Self::reduce(result)
    }
}

/// An element `c0 + c1 * u` of the quadratic extension of the base field, where `u^2 = -1`.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Fq2 {
    c0: Fq,
    c1: Fq,
}

impl Fq2 {
    const ZERO: Self = Self {
        c0: Fq::ZERO,
        c1: Fq::ZERO,
    };
    const ONE: Self = Self {
        c0: ONE,
        c1: Fq::ZERO,
    };

    fn is_zero(&self) -> bool {
        *self == Self::ZERO
    }

    fn add(&self, other: &Self) -> Self {
        Self {
            c0: self.c0.add(&other.c0),
            c1: self.c1.add(&other.c1),
        }
    }

    fn sub(&self, other: &Self) -> Self {
        Self {
            c0: self.c0.sub(&other.c0),
            c1: self.c1.sub(&other.c1),
        }
    }

    fn double(&self) -> Self {
        self.add(self)
    }

    fn neg(&self) -> Self {
        Self {
            c0: self.c0.neg(),
            c1: self.c1.neg(),
        }
    }

    fn conjugate(&self) -> Self {
        Self {
            c0: self.c0,
            c1: self.c1.neg(),
        }
    }

    #[inline(never)]
    fn mul(&self, other: &Self) -> Self {
        let real = self.c0.mul(&other.c0);
        let imaginary = self.c1.mul(&other.c1);
        let cross = self.c0.add(&self.c1).mul(&other.c0.add(&other.c1));

        Self {
            c0: real.sub(&imaginary),
            c1: cross.sub(&real).sub(&imaginary),
        }
    }

    #[inline(never)]
    fn square(&self) -> Self {
        Self {
            c0: self.c0.add(&self.c1).mul(&self.c0.sub(&self.c1)),
            c1: self.c0.mul(&self.c1).double(),
        }
    }
}

/// A point of the twist in Jacobian coordinates. The point at infinity has `z = 0`.
///
/// The formulas are `dbl-2009-l`, `madd-2007-bl` and `add-2007-bl` of
/// <https://hyperelliptic.org/EFD/g1p/auto-shortw-jacobian-0.html>.
#[derive(Clone, Copy)]
struct G2 {
    x: Fq2,
    y: Fq2,
    z: Fq2,
}

impl G2 {
    const INFINITY: Self = Self {
        x: Fq2::ONE,
        y: Fq2::ONE,
        z: Fq2::ZERO,
    };

    fn is_infinity(&self) -> bool {
        self.z.is_zero()
    }

    fn double(&self) -> Self {
        let xx = self.x.square();
        let yy = self.y.square();
        let yyyy = yy.square();
        let s = self.x.add(&yy).square().sub(&xx).sub(&yyyy).double();
        let m = xx.double().add(&xx);
        let x3 = m.square().sub(&s.double());

        Self {
            x: x3,
            y: m.mul(&s.sub(&x3)).sub(&yyyy.double().double().double()),
            z: self.y.mul(&self.z).double(),
        }
    }

    /// Adds the point with the affine coordinates `(x2, y2)`.
    fn add_affine(&self, x2: &Fq2, y2: &Fq2) -> Self {
        if self.is_infinity() {
            return Self {
                x: *x2,
                y: *y2,
                z: Fq2::ONE,
            };
        }

        let z1z1 = self.z.square();
        let h = x2.mul(&z1z1).sub(&self.x);
        let half_r = y2.mul(&self.z).mul(&z1z1).sub(&self.y);

        if h.is_zero() {
            // The points have the same `x`: they are equal or opposite.
            return if half_r.is_zero() {
                self.double()
            } else {
                Self::INFINITY
            };
        }

        let hh = h.square();
        let four_hh = hh.double().double();
        let four_hhh = h.mul(&four_hh);
        let r = half_r.double();
        let v = self.x.mul(&four_hh);
        let x3 = r.square().sub(&four_hhh).sub(&v.double());

        Self {
            x: x3,
            y: r.mul(&v.sub(&x3)).sub(&self.y.mul(&four_hhh).double()),
            z: self.z.add(&h).square().sub(&z1z1).sub(&hh),
        }
    }

    fn add(&self, other: &Self) -> Self {
        if self.is_infinity() {
            return *other;
        }

        if other.is_infinity() {
            return *self;
        }

        let z1z1 = self.z.square();
        let z2z2 = other.z.square();
        let u1 = self.x.mul(&z2z2);
        let s1 = self.y.mul(&other.z).mul(&z2z2);
        let h = other.x.mul(&z1z1).sub(&u1);
        let half_r = other.y.mul(&self.z).mul(&z1z1).sub(&s1);

        if h.is_zero() {
            // The points have the same `x`: they are equal or opposite.
            return if half_r.is_zero() {
                self.double()
            } else {
                Self::INFINITY
            };
        }

        let four_hh = h.double().square();
        let four_hhh = h.mul(&four_hh);
        let r = half_r.double();
        let v = u1.mul(&four_hh);
        let x3 = r.square().sub(&four_hhh).sub(&v.double());

        Self {
            x: x3,
            y: r.mul(&v.sub(&x3)).sub(&s1.mul(&four_hhh).double()),
            z: self.z.add(&other.z).square().sub(&z1z1).sub(&z2z2).mul(&h),
        }
    }

    /// Applies the untwist-Frobenius-twist endomorphism `ψ`.
    ///
    /// In affine coordinates it maps `(x, y)` to `(x̄ * (9+u)^((p-1)/3), ȳ * (9+u)^((p-1)/2))`.
    /// The conjugation is a field automorphism, so in Jacobian coordinates it applies to every
    /// coordinate.
    fn psi(&self) -> Self {
        Self {
            x: self.x.conjugate().mul(&PSI_X),
            y: self.y.conjugate().mul(&PSI_Y),
            z: self.z.conjugate(),
        }
    }

    fn is_equal(&self, other: &Self) -> bool {
        if self.is_infinity() || other.is_infinity() {
            return self.is_infinity() && other.is_infinity();
        }

        let z1z1 = self.z.square();
        let z2z2 = other.z.square();

        self.x.mul(&z2z2) == other.x.mul(&z1z1)
            && self.y.mul(&other.z).mul(&z2z2) == other.y.mul(&self.z).mul(&z1z1)
    }
}

/// Checks that the point `P = (x, y)` of the twist belongs to `G2`, its subgroup of order `r`.
///
/// Tests `[s+1]P + ψ([s]P) + ψ²([s]P) = ψ³([2s]P)`, where `s` is the seed of the curve. `ψ`
/// multiplies the points of `G2` by `p`, and `s + 1 + sp + sp² - 2sp³` is a multiple of `r`, so
/// every point of `G2` passes. Any other point of the twist fails: the resultant of
/// `s + 1 + sψ + sψ² - 2sψ³` and of the characteristic polynomial of `ψ` annihilates the points
/// that pass, and `r` is its only common factor with the order of the twist.
fn is_in_g2_subgroup(x: &Fq2, y: &Fq2) -> bool {
    // [s]P, starting from the top bit of the seed.
    let mut multiple = G2 {
        x: *x,
        y: *y,
        z: Fq2::ONE,
    };
    let triple = multiple.double().add_affine(x, y);
    let negative_y = y.neg();
    let negative_triple = G2 {
        y: triple.y.neg(),
        ..triple
    };

    for &digit in SEED_DIGITS[..SEED_DIGITS.len() - 1].iter().rev() {
        multiple = multiple.double();
        multiple = match digit {
            1 => multiple.add_affine(x, y),
            -1 => multiple.add_affine(x, &negative_y),
            3 => multiple.add(&triple),
            -3 => multiple.add(&negative_triple),
            _ => multiple,
        };
    }
    // ψ([s]P)
    let psi = multiple.psi();
    // ψ²([s]P)
    let psi2 = psi.psi();
    // [s+1]P
    let next_multiple = multiple.add_affine(x, y);

    next_multiple
        .add(&psi)
        .add(&psi2)
        .is_equal(&psi2.psi().double())
}

/// Reads a field element at the offset. An input that ends earlier is padded with zeros.
fn read_fq(input: &[u8], offset: usize) -> Result<Fq, Bn254Error> {
    let mut bytes = [0; FQ_LEN];
    if let Some(tail) = input.get(offset..) {
        let len = tail.len().min(FQ_LEN);
        bytes[..len].copy_from_slice(&tail[..len]);
    }

    Fq::from_be_bytes(&bytes).ok_or(Bn254Error::FieldPointNotAMember)
}

/// Reads an element of the extension field: the imaginary part goes first.
fn read_fq2(input: &[u8], offset: usize) -> Result<Fq2, Bn254Error> {
    let c1 = read_fq(input, offset)?;
    let c0 = read_fq(input, offset + FQ_LEN)?;

    Ok(Fq2 { c0, c1 })
}

/// Checks that the input starts with a valid encoding of a G1 point. An input shorter than the
/// encoding is padded with zeros.
pub fn validate_g1_point(input: &[u8]) -> Result<(), Bn254Error> {
    let x = read_fq(input, 0)?;
    let y = read_fq(input, FQ_LEN)?;

    // The point at infinity is encoded as `(0, 0)`. The order of the curve is prime, so every
    // other point of the curve is in G1.
    if (x.is_zero() && y.is_zero()) || y.mul(&y) == x.mul(&x).mul(&x).add(&B) {
        Ok(())
    } else {
        Err(Bn254Error::AffineGFailedToCreate)
    }
}

/// Checks that the input starts with a valid encoding of a G2 point. An input shorter than the
/// encoding is padded with zeros.
pub fn validate_g2_point(input: &[u8]) -> Result<(), Bn254Error> {
    let x = read_fq2(input, 0)?;
    let y = read_fq2(input, FQ2_LEN)?;

    // The point at infinity is encoded as `(0, 0)`.
    if (x.is_zero() && y.is_zero())
        || (y.square() == x.square().mul(&x).add(&TWIST_B) && is_in_g2_subgroup(&x, &y))
    {
        Ok(())
    } else {
        Err(Bn254Error::AffineGFailedToCreate)
    }
}

#[cfg(all(test, not(feature = "contract")))]
mod tests {
    use ark_bn254::{Fq as ArkFq, Fq2 as ArkFq2, Fr, G1Affine, G2Affine};
    use ark_ec::{AffineRepr, CurveGroup, PrimeGroup};
    use ark_ff::{BigInteger, PrimeField, Zero};

    use super::{Bn254Error, FQ_LEN, Fq, LIMB_BITS, LIMBS, validate_g1_point, validate_g2_point};

    /// The cofactor of the twist divided by its factors 10069, 5864401, 1875725156269 and
    /// 10069 * 5864401. They turn a point outside `G2` into a point of that small order.
    const SMALL_ORDER_COFACTORS: [[u64; 4]; 4] = [
        [
            0x6c3c_d334_915f_1659,
            0x2071_42f7_671a_f448,
            0x9e28_bcf6_5b56_81da,
            0x0001_3af7_a58f_ce69,
        ],
        [
            0xd386_5bed_5671_0dfd,
            0xd47f_2c69_679e_3e75,
            0x67a5_f866_0434_f091,
            0x0000_008a_712e_2645,
        ],
        [
            0x5745_5809_a595_4261,
            0x2274_8997_3709_a736,
            0x6f7c_b3fd_5082_f93b,
            0x0000_0000_001c_5dc5,
        ],
        [
            0xaf6c_d49c_00d8_fc09,
            0x5a33_b9e8_abb3_d17a,
            0x30bf_cb44_c899_abde,
            0x0000_0000_0385_13a8,
        ],
    ];

    /// A xorshift generator: the tests need reproducible values, not good randomness.
    struct Rng(u64);

    impl Rng {
        const fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        /// Returns a field element; some of them have long runs of zero or one bits.
        fn fq(&mut self) -> ArkFq {
            let mut bytes = [0; FQ_LEN];
            for chunk in bytes.chunks_mut(8) {
                chunk.copy_from_slice(&self.next().to_be_bytes());
            }
            match self.next() % 8 {
                0 => bytes[..16].fill(0),
                1 => bytes[16..].fill(0xff),
                2 => bytes[..31].fill(0),
                _ => {}
            }
            ArkFq::from_be_bytes_mod_order(&bytes)
        }
    }

    fn fq_bytes(value: ArkFq) -> [u8; FQ_LEN] {
        value.into_bigint().to_bytes_be().try_into().unwrap()
    }

    fn from_ark(value: ArkFq) -> Fq {
        Fq::from_be_bytes(&fq_bytes(value)).unwrap()
    }

    fn to_ark(value: &Fq) -> ArkFq {
        // A multiplication by the plain one leaves the Montgomery form.
        let mut one = [0; LIMBS];
        one[0] = 1;
        let plain = value.mul(&Fq(one));

        plain.0.iter().rev().fold(ArkFq::zero(), |acc, limb| {
            acc * ArkFq::from(1u64 << LIMB_BITS) + ArkFq::from(*limb)
        })
    }

    fn g1_bytes(x: ArkFq, y: ArkFq) -> Vec<u8> {
        [fq_bytes(x), fq_bytes(y)].concat()
    }

    fn g2_bytes(x: ArkFq2, y: ArkFq2) -> Vec<u8> {
        [
            fq_bytes(x.c1),
            fq_bytes(x.c0),
            fq_bytes(y.c1),
            fq_bytes(y.c0),
        ]
        .concat()
    }

    const fn expected(is_valid: bool) -> Result<(), Bn254Error> {
        if is_valid {
            Ok(())
        } else {
            Err(Bn254Error::AffineGFailedToCreate)
        }
    }

    /// Compares the validation of a G1 point with `ark` and returns the verdict.
    #[track_caller]
    fn check_g1(x: ArkFq, y: ArkFq) -> bool {
        let is_valid = (x.is_zero() && y.is_zero()) || G1Affine::new_unchecked(x, y).is_on_curve();
        assert_eq!(validate_g1_point(&g1_bytes(x, y)), expected(is_valid));
        is_valid
    }

    /// Compares the validation of a G2 point with `ark` and returns the verdict.
    #[track_caller]
    fn check_g2(point: G2Affine) -> bool {
        let (x, y) = point.xy().unwrap_or_default();
        let unchecked = G2Affine::new_unchecked(x, y);
        let is_valid = point.is_zero()
            || (unchecked.is_on_curve() && unchecked.is_in_correct_subgroup_assuming_on_curve());
        assert_eq!(validate_g2_point(&g2_bytes(x, y)), expected(is_valid));
        is_valid
    }

    #[test]
    fn test_field_arithmetic() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        let mut values = vec![
            ArkFq::zero(),
            ArkFq::from(1u64),
            -ArkFq::from(1u64),
            -ArkFq::from(2u64),
            ArkFq::from(u64::MAX),
        ];
        values.extend((0..200).map(|_| rng.fq()));

        for (i, a) in values.iter().enumerate() {
            let x = from_ark(*a);
            assert_eq!(to_ark(&x), *a);
            assert_eq!(to_ark(&x.neg()), -*a);
            assert_eq!(to_ark(&x.double()), *a + *a);

            for b in values.iter().skip(i % 7).step_by(11) {
                let y = from_ark(*b);
                assert_eq!(to_ark(&x.mul(&y)), *a * *b);
                assert_eq!(to_ark(&x.add(&y)), *a + *b);
                assert_eq!(to_ark(&x.sub(&y)), *a - *b);
            }
        }
    }

    #[test]
    fn test_field_membership() {
        let modulus: [u8; FQ_LEN] = ArkFq::MODULUS.to_bytes_be().try_into().unwrap();
        let mut below = modulus;
        below[FQ_LEN - 1] -= 1;
        let mut above = modulus;
        above[FQ_LEN - 1] += 1;

        assert!(Fq::from_be_bytes(&[0; FQ_LEN]).is_some());
        assert!(Fq::from_be_bytes(&below).is_some());
        assert!(Fq::from_be_bytes(&modulus).is_none());
        assert!(Fq::from_be_bytes(&above).is_none());
        assert!(Fq::from_be_bytes(&[0xff; FQ_LEN]).is_none());
    }

    #[test]
    fn test_g1_validation() {
        let mut rng = Rng(0x1234_5678_9abc_def1);
        let zero = [0; FQ_LEN];
        let modulus = ArkFq::MODULUS.to_bytes_be();

        assert!(check_g1(ArkFq::zero(), ArkFq::zero()));
        for i in 1..=64u64 {
            let point = (G1Affine::generator() * Fr::from(rng.next())).into_affine();
            assert!(check_g1(point.x, point.y));
            assert!(check_g1(point.x, -point.y));
            assert!(!check_g1(point.x, point.y + ArkFq::from(i)));
            check_g1(rng.fq(), rng.fq());
        }

        assert_eq!(
            validate_g1_point(&[&modulus[..], &zero[..]].concat()),
            Err(Bn254Error::FieldPointNotAMember)
        );
        assert_eq!(
            validate_g1_point(&[&zero[..], &modulus[..]].concat()),
            Err(Bn254Error::FieldPointNotAMember)
        );
    }

    #[test]
    fn test_g1_validation_pads_short_input() {
        let generator = g1_bytes(ArkFq::from(1u64), ArkFq::from(2u64));

        assert_eq!(validate_g1_point(&[]), Ok(()));
        assert_eq!(validate_g1_point(&generator), Ok(()));
        // A longer input is read up to the end of the point.
        assert_eq!(
            validate_g1_point(&[&generator[..], &[0xff; 8]].concat()),
            Ok(())
        );
        // Without its last byte `y` is zero.
        assert_eq!(
            validate_g1_point(&generator[..generator.len() - 1]),
            Err(Bn254Error::AffineGFailedToCreate)
        );
    }

    #[test]
    fn test_g2_validation() {
        let mut rng = Rng(0x0fed_cba9_8765_4321);
        let mut verdicts = vec![check_g2(G2Affine::zero()), check_g2(G2Affine::generator())];

        for i in 1..=24u64 {
            let in_g2 = (G2Affine::generator() * Fr::from(rng.next())).into_affine();
            verdicts.push(check_g2(in_g2));
            // A point off the twist.
            verdicts.push(check_g2(G2Affine::new_unchecked(
                in_g2.x,
                in_g2.y + in_g2.x,
            )));

            // A point of the twist picked by its `x` has a component outside `G2`.
            let x = ArkFq2::new(ArkFq::from(i), ArkFq::from(i * i));
            let Some(point) = G2Affine::get_point_from_x_unchecked(x, i % 2 == 0) else {
                continue;
            };
            verdicts.push(check_g2(point));
            verdicts.push(check_g2(point.clear_cofactor()));

            let outside = point.mul_bigint(Fr::MODULUS);
            verdicts.push(check_g2(outside.into_affine()));
            for cofactor in SMALL_ORDER_COFACTORS {
                let small_order = outside.mul_bigint(cofactor);
                for factor in [1, 2, 3, 5, 1000, rng.next()] {
                    let multiple = small_order.mul_bigint([factor]);
                    verdicts.push(check_g2(multiple.into_affine()));
                    // A point of `G2` shifted by a point of a small order.
                    verdicts.push(check_g2((multiple + in_g2).into_affine()));
                }
            }
        }

        assert!(verdicts.iter().filter(|is_valid| **is_valid).count() > 30);
        assert!(verdicts.iter().filter(|is_valid| !**is_valid).count() > 300);
    }
}
