//! Headers and steps.
//!
//! ```text
//! GuestSeed  ()          ()     -> Opened(event, root, N, domain)       membership only (fits the 4096-gate rank)
//! BindConsent Opened     ()     -> GuestTicket(event, root, N, ck)      ck = H(CONSENT, H(domain, N), H(pk_lo, pk_hi))
//! Accept     GuestTicket ()     -> Batch(event, root, acc=H(LEAF,N), 1) usher
//! Merge      Batch       Batch  -> Batch(event, root, H(MERGE,a,b), n+m) usher, roots must match
//! Genesis    ()          ()     -> Epoch(event, H(GENESIS,event), 0, 0)
//! Seal       Epoch       Batch  -> Epoch(event, H(ANCHOR,anchor,root), H(EPOCH_ACC,acc,b), n+m)
//! ```

use crate::hash::{hash, tag};
use ragu::{
    drivers::{Driver, DriverValue},
    gadgets::{Bound, Gadget, Kind},
    header::{Header, Padding, Suffix},
    maybe::Maybe,
    pasta::{Fp, Pasta},
    primitives::{
        allocator::{Allocator, Standard},
        io::Write,
        Boolean, Element, GadgetExt,
    },
    step::{Encoded, Index, Oracles, Step},
    Cycle, Result,
};

/// Merkle depth of the production guest tree (sezs-0001).
pub const DEPTH: usize = sezs_ticket_v2::DEPTH;
/// Header width in field elements: four data elements plus Ragu's suffix
/// slot (Ragu requires the encoding to fit in HEADER_SIZE - 1).
pub const HEADER_SIZE: usize = 5;

/// Four field elements; every header here is four elements wide.
#[derive(Gadget, Write)]
pub struct Quad<'dr, D: Driver<'dr>> {
    pub a: Element<'dr, D>,
    pub b: Element<'dr, D>,
    pub c: Element<'dr, D>,
    pub d: Element<'dr, D>,
}

pub type QuadData = (Fp, Fp, Fp, Fp);

fn alloc_quad<'dr, D: Driver<'dr, F = Fp>, A: Allocator<'dr, D>>(
    dr: &mut D,
    allocator: &mut A,
    w: DriverValue<D, QuadData>,
) -> Result<Quad<'dr, D>> {
    Ok(Quad {
        a: Element::alloc(dr, allocator, w.as_ref().map(|x| x.0))?,
        b: Element::alloc(dr, allocator, w.as_ref().map(|x| x.1))?,
        c: Element::alloc(dr, allocator, w.as_ref().map(|x| x.2))?,
        d: Element::alloc(dr, allocator, w.as_ref().map(|x| x.3))?,
    })
}

fn quad_data<'dr, D: Driver<'dr, F = Fp>>(q: &Quad<'dr, D>) -> DriverValue<D, QuadData> {
    D::just(|| {
        (
            **q.a.value().snag(),
            **q.b.value().snag(),
            **q.c.value().snag(),
            **q.d.value().snag(),
        )
    })
}

macro_rules! quad_header {
    ($name:ident, $suffix:expr, $doc:literal) => {
        #[doc = $doc]
        pub struct $name;
        impl Header<Fp> for $name {
            const SUFFIX: Suffix = Suffix::new($suffix);
            type OnlinePolyCommit = (Padding, Padding);
            type Data = QuadData;
            type Output = Kind![Fp; Quad<'_, _>];
            fn encode<'dr, D: Driver<'dr, F = Fp>, A: Allocator<'dr, D>>(
                dr: &mut D,
                allocator: &mut A,
                witness: DriverValue<D, Self::Data>,
            ) -> Result<Bound<'dr, D, Self::Output>> {
                alloc_quad(dr, allocator, witness)
            }
        }
    };
}

quad_header!(
    Opened,
    3,
    "`(event, root, nullifier, domain)`: membership opening. Consent is the next step."
);
quad_header!(
    GuestTicket,
    0,
    "`(event, root, nullifier, consent_key)`: one valid ticket against `root`."
);
quad_header!(
    Batch,
    1,
    "`(event, root, acc, count)`: `count` distinct-by-construction admissions under one root."
);
quad_header!(
    Epoch,
    2,
    "`(event, anchor, acc, count)`: sealed batches; `anchor` chains every batch root."
);

fn konst<'dr, D: Driver<'dr, F = Fp>>(dr: &mut D, x: u64) -> Element<'dr, D> {
    Element::constant(dr, Fp::from(x))
}

/// Holder witness for one ticket.
#[derive(Clone, Debug)]
pub struct TicketWitness {
    pub secret: Fp,
    pub sku: Fp,
    pub event: Fp,
    pub domain: Fp,
    pub siblings: [Fp; DEPTH],
    /// `bits[i]` = the running node is the RIGHT child at level i (sezs-0001).
    pub bits: [bool; DEPTH],
    /// 40-byte public key. `GuestSeed` does not read it. `BindConsent` commits
    /// whatever halves it is given. It is not a public input, and this circuit
    /// does not check that it is the key stored at print.
    pub bonsai_pk: [u8; 40],
}

/// Seed: membership and the nullifier. Computes `C = H(secret, sku, event)`
/// (sezs-0001 order), walks the depth-10 path with private direction bits,
/// and derives `N = H(secret, event)`. The header's fourth field is the
/// domain. The consent commitment is [`BindConsent`]: one Poseidon-heavy
/// step is already at Ragu's wallet rank (4096 gates).
pub struct GuestSeed;

impl Step<Pasta> for GuestSeed {
    const INDEX: Index = Index::new(0);
    type Witness<'source> = TicketWitness;
    type Aux<'source> = ();
    type Left = ();
    type Right = ();
    type Output = Opened;

    fn witness<'dr, 'source: 'dr, D: Driver<'dr, F = Fp>, const HS: usize>(
        &self,
        dr: &mut D,
        _: &mut Oracles<'_, 'dr, D, Pasta, Self>,
        w: DriverValue<D, TicketWitness>,
        _: DriverValue<D, ()>,
        _: DriverValue<D, ()>,
    ) -> Result<(
        (
            Encoded<'dr, D, (), HS>,
            Encoded<'dr, D, (), HS>,
            Encoded<'dr, D, Opened, HS>,
        ),
        DriverValue<D, QuadData>,
        DriverValue<D, ()>,
    )>
    where
        Self: 'dr,
    {
        let al = &mut Standard::new();
        let secret = Element::alloc(dr, al, w.as_ref().map(|w| w.secret))?;
        let sku = Element::alloc(dr, al, w.as_ref().map(|w| w.sku))?;
        let event = Element::alloc(dr, al, w.as_ref().map(|w| w.event))?;
        let domain = Element::alloc(dr, al, w.as_ref().map(|w| w.domain))?;
        let mut cur = hash(dr, &[secret.clone(), sku, event.clone()])?;
        for i in 0..DEPTH {
            let sib = Element::alloc(dr, al, w.as_ref().map(|w| w.siblings[i]))?;
            let bit = Boolean::alloc(dr, al, w.as_ref().map(|w| w.bits[i]))?;
            // bit = 1: running node is the right child.
            let left = bit.conditional_select(dr, &cur, &sib)?;
            let right = bit.conditional_select(dr, &sib, &cur)?;
            cur = hash(dr, &[left, right])?;
        }
        let nf = hash(dr, &[secret, event.clone()])?;
        let out = Quad {
            a: event,
            b: cur,
            c: nf,
            d: domain,
        };
        let data = quad_data(&out);
        Ok((
            (
                Encoded::from_gadget(()),
                Encoded::from_gadget(()),
                Encoded::from_gadget(out),
            ),
            data,
            D::unit(),
        ))
    }
}

/// Usher: turn a verified guest ticket into a one-admission batch.
pub struct Accept;

impl Step<Pasta> for Accept {
    const INDEX: Index = Index::new(1);
    type Witness<'source> = ();
    type Aux<'source> = ();
    type Left = GuestTicket;
    type Right = ();
    type Output = Batch;

    fn witness<'dr, 'source: 'dr, D: Driver<'dr, F = Fp>, const HS: usize>(
        &self,
        dr: &mut D,
        _: &mut Oracles<'_, 'dr, D, Pasta, Self>,
        _: DriverValue<D, ()>,
        left: DriverValue<D, QuadData>,
        _: DriverValue<D, ()>,
    ) -> Result<(
        (
            Encoded<'dr, D, GuestTicket, HS>,
            Encoded<'dr, D, (), HS>,
            Encoded<'dr, D, Batch, HS>,
        ),
        DriverValue<D, QuadData>,
        DriverValue<D, ()>,
    )>
    where
        Self: 'dr,
    {
        let al = &mut Standard::new();
        let left = Encoded::new(dr, al, left)?;
        let g: &Quad<'dr, D> = left.as_gadget();
        let t = konst(dr, tag::LEAF);
        let acc = hash(dr, &[t, g.c.clone()])?;
        let out = Quad {
            a: g.a.clone(),
            b: g.b.clone(),
            c: acc,
            d: Element::one(),
        };
        let data = quad_data(&out);
        Ok((
            (left, Encoded::from_gadget(()), Encoded::from_gadget(out)),
            data,
            D::unit(),
        ))
    }
}

/// Usher: merge two batches under the same event and root.
pub struct Merge;

impl Step<Pasta> for Merge {
    const INDEX: Index = Index::new(2);
    type Witness<'source> = ();
    type Aux<'source> = ();
    type Left = Batch;
    type Right = Batch;
    type Output = Batch;

    fn witness<'dr, 'source: 'dr, D: Driver<'dr, F = Fp>, const HS: usize>(
        &self,
        dr: &mut D,
        _: &mut Oracles<'_, 'dr, D, Pasta, Self>,
        _: DriverValue<D, ()>,
        left: DriverValue<D, QuadData>,
        right: DriverValue<D, QuadData>,
    ) -> Result<(
        (
            Encoded<'dr, D, Batch, HS>,
            Encoded<'dr, D, Batch, HS>,
            Encoded<'dr, D, Batch, HS>,
        ),
        DriverValue<D, QuadData>,
        DriverValue<D, ()>,
    )>
    where
        Self: 'dr,
    {
        let al = &mut Standard::new();
        let left = Encoded::new(dr, al, left)?;
        let right = Encoded::new(dr, al, right)?;
        let (l, r): (&Quad<'dr, D>, &Quad<'dr, D>) = (left.as_gadget(), right.as_gadget());
        l.a.enforce_equal(dr, &r.a)?; // same event
        l.b.enforce_equal(dr, &r.b)?; // same guest root
        let t = konst(dr, tag::MERGE);
        let acc = hash(dr, &[t, l.c.clone(), r.c.clone()])?;
        let count = l.d.add(dr, &r.d);
        let out = Quad {
            a: l.a.clone(),
            b: l.b.clone(),
            c: acc,
            d: count,
        };
        let data = quad_data(&out);
        Ok(((left, right, Encoded::from_gadget(out)), data, D::unit()))
    }
}

/// Start an event's epoch chain.
pub struct Genesis;

impl Step<Pasta> for Genesis {
    const INDEX: Index = Index::new(3);
    type Witness<'source> = Fp;
    type Aux<'source> = ();
    type Left = ();
    type Right = ();
    type Output = Epoch;

    fn witness<'dr, 'source: 'dr, D: Driver<'dr, F = Fp>, const HS: usize>(
        &self,
        dr: &mut D,
        _: &mut Oracles<'_, 'dr, D, Pasta, Self>,
        event: DriverValue<D, Fp>,
        _: DriverValue<D, ()>,
        _: DriverValue<D, ()>,
    ) -> Result<(
        (
            Encoded<'dr, D, (), HS>,
            Encoded<'dr, D, (), HS>,
            Encoded<'dr, D, Epoch, HS>,
        ),
        DriverValue<D, QuadData>,
        DriverValue<D, ()>,
    )>
    where
        Self: 'dr,
    {
        let al = &mut Standard::new();
        let event = Element::alloc(dr, al, event)?;
        let t = konst(dr, tag::GENESIS);
        let anchor = hash(dr, &[t, event.clone()])?;
        let out = Quad {
            a: event,
            b: anchor,
            c: Element::zero(dr),
            d: Element::zero(dr),
        };
        let data = quad_data(&out);
        Ok((
            (
                Encoded::from_gadget(()),
                Encoded::from_gadget(()),
                Encoded::from_gadget(out),
            ),
            data,
            D::unit(),
        ))
    }
}

/// Seal a batch into the epoch chain.
pub struct Seal;

impl Step<Pasta> for Seal {
    const INDEX: Index = Index::new(4);
    type Witness<'source> = ();
    type Aux<'source> = ();
    type Left = Epoch;
    type Right = Batch;
    type Output = Epoch;

    fn witness<'dr, 'source: 'dr, D: Driver<'dr, F = Fp>, const HS: usize>(
        &self,
        dr: &mut D,
        _: &mut Oracles<'_, 'dr, D, Pasta, Self>,
        _: DriverValue<D, ()>,
        left: DriverValue<D, QuadData>,
        right: DriverValue<D, QuadData>,
    ) -> Result<(
        (
            Encoded<'dr, D, Epoch, HS>,
            Encoded<'dr, D, Batch, HS>,
            Encoded<'dr, D, Epoch, HS>,
        ),
        DriverValue<D, QuadData>,
        DriverValue<D, ()>,
    )>
    where
        Self: 'dr,
    {
        let al = &mut Standard::new();
        let left = Encoded::new(dr, al, left)?;
        let right = Encoded::new(dr, al, right)?;
        let (e, b): (&Quad<'dr, D>, &Quad<'dr, D>) = (left.as_gadget(), right.as_gadget());
        e.a.enforce_equal(dr, &b.a)?;
        let t = konst(dr, tag::ANCHOR);
        let anchor = hash(dr, &[t, e.b.clone(), b.b.clone()])?;
        let t = konst(dr, tag::EPOCH_ACC);
        let acc = hash(dr, &[t, e.c.clone(), b.c.clone()])?;
        let count = e.d.add(dr, &b.d);
        let out = Quad {
            a: e.a.clone(),
            b: anchor,
            c: acc,
            d: count,
        };
        let data = quad_data(&out);
        Ok(((left, right, Encoded::from_gadget(out)), data, D::unit()))
    }
}

/// The two field halves of a Bonsai public key.
#[derive(Clone, Copy, Debug)]
pub struct PkHalves {
    pub lo: Fp,
    pub hi: Fp,
}

/// Bind the Bonsai public key. `ck = H(CONSENT, H(domain, N), H(pk_lo, pk_hi))`.
/// Split from [`GuestSeed`] so each step stays inside the 4096-gate wallet rank.
pub struct BindConsent;

impl Step<Pasta> for BindConsent {
    const INDEX: Index = Index::new(5);
    type Witness<'source> = PkHalves;
    type Aux<'source> = ();
    type Left = Opened;
    type Right = ();
    type Output = GuestTicket;

    fn witness<'dr, 'source: 'dr, D: Driver<'dr, F = Fp>, const HS: usize>(
        &self,
        dr: &mut D,
        _: &mut Oracles<'_, 'dr, D, Pasta, Self>,
        w: DriverValue<D, PkHalves>,
        left: DriverValue<D, QuadData>,
        _: DriverValue<D, ()>,
    ) -> Result<(
        (
            Encoded<'dr, D, Opened, HS>,
            Encoded<'dr, D, (), HS>,
            Encoded<'dr, D, GuestTicket, HS>,
        ),
        DriverValue<D, QuadData>,
        DriverValue<D, ()>,
    )>
    where
        Self: 'dr,
    {
        let al = &mut Standard::new();
        let left = Encoded::new(dr, al, left)?;
        let g: &Quad<'dr, D> = left.as_gadget();
        let pk_lo = Element::alloc(dr, al, w.as_ref().map(|w| w.lo))?;
        let pk_hi = Element::alloc(dr, al, w.as_ref().map(|w| w.hi))?;
        let pk_com = hash(dr, &[pk_lo, pk_hi])?;
        let folded = hash(dr, &[g.d.clone(), g.c.clone()])?;
        let t = konst(dr, tag::CONSENT);
        let ck = hash(dr, &[t, folded, pk_com])?;
        let out = Quad {
            a: g.a.clone(),
            b: g.b.clone(),
            c: g.c.clone(),
            d: ck,
        };
        let data = quad_data(&out);
        Ok((
            (left, Encoded::from_gadget(()), Encoded::from_gadget(out)),
            data,
            D::unit(),
        ))
    }
}

pub type App = ragu::Application<'static, Pasta, ragu::WalletRank, HEADER_SIZE>;

/// Register the steps (in index order) and finalize.
pub fn app() -> Result<App> {
    let params = ragu::pcd::pasta::baked();
    ragu::ApplicationBuilder::<Pasta, ragu::WalletRank, HEADER_SIZE>::new()
        .register(GuestSeed)?
        .register(Accept)?
        .register(Merge)?
        .register(Genesis)?
        .register(Seal)?
        .register(BindConsent)?
        .finalize(params)
}

#[allow(dead_code)]
fn _assert_cycle() {
    fn f<C: Cycle>() {}
    f::<Pasta>();
}
