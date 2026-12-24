//! cinch-route: the fixed half of cinch-project's `crates` and `pypi` routes.
//!
//! A Cinch program calls a Rust function by declaring its path as a foreign import's symbol,
//! and a Python one by `py:` and its dotted name:
//!
//! ```text
//! foreign import ccall "memchr::memmem::find" find: Held -> Held -> [IO] I64
//! foreign import ccall "py:pyarrow.compute.sum" pc-sum: Held -> [IO] Held
//! foreign import ccall "py:pyarrow.compute.sum(min_count=)" pc-sum-min: Held -> I64 -> [IO] Held
//! foreign import ccall "<sha2::Sha256 as sha2::Digest>::digest(&[u8])" sha256: Held -> [IO] Held
//! ```
//!
//! A Python symbol may end in a parenthesised list binding the trailing parameters, in order,
//! to keywords (`name=`), to a sequence spread as positional arguments (`*`) or to a mapping
//! spread as keywords (`**`); the parameters before them are positional. A Rust symbol may
//! end in a parenthesised list of one Rust type per parameter (`_` infers it), which pins a
//! generic parameter (`impl AsRef<[u8]>`) inference cannot choose. Either kind may end in
//! `~tag`, which tells two declarations of one function apart and is otherwise ignored.
//!
//! cinch-project reads those declarations from the program's sources and builds a bridge (a
//! static library rooted at `bridge.rs`) in which each becomes one instantiation of [`rust_import!`]
//! or [`python_import!`]: an `extern "C"` function under the declared symbol whose arguments
//! and result are converted by the traits here, chosen by the declared Cinch types. The Rust
//! parameter types come from the function itself, by inference, so a declaration states only
//! what Cinch passes.
//!
//! What crosses, by declared Cinch type:
//!
//! - **A machine scalar** (`I64`, `U8`, `F64`, ...) is a Rust scalar argument ([`FromC`]),
//!   converted checked: a value that does not fit the parameter stops the process, naming
//!   the import. An `I64` is a `u64` or `usize` parameter's bits. A result converts by
//!   [`IntoC`]; `None` and `Err` give the type's failure value ([`Failed`]: `I64`'s minimum,
//!   an unsigned type's maximum, NaN), and an `Err` is kept for `route-error`.
//! - **`Held`** is a value the bridge holds for the program: a Rust value a call returned, a
//!   Python object, or a view of Cinch bytes the program lent (`with-text`, `with-bytes` in
//!   `route/held`). As an argument it is lent ([`Lend`]): `&T` or `&mut T` of the value it
//!   holds, `&[u8]`, `&str` or `&Path` of a view or an owned string. As a result, the value is
//!   held ([`spec`]); `Err` and `None` give an empty `Held` (`held-ok` is False), the
//!   `Err` kept as above. A `Held` is never null: Cinch requires an opaque handle to be a
//!   pointer.
//! - **`Given`** gives the held value away ([`Take`]): the parameter takes it by value and the
//!   `Held` is left empty. A view given becomes an owned `String`, `Vec<u8>` or `PathBuf`.
//! - **`Buffer`** is bytes the bridge owns, lent mutably ([`LendMut`]) as `&mut [u8]` or
//!   `&mut Vec<u8>`, the call's writes kept for the program to read (`buffer-bytes`). It is
//!   made by `zeroes` or returned by a Rust call declared to give one (a `Vec<u8>` as it is,
//!   any other `AsRef<[u8]>` copied, [`spec::BufferSpec`]), never from Cinch's own
//!   bytes: Cinch's bytes are immutable, so no call writes them, and a `Held` (a view among
//!   them) is a different Cinch type, refused where a `Buffer` is declared. Rust route only.
//!
//! Python arguments convert by [`py::ToPy`], results by [`py::FromPy`]. A program releases
//! each `Held` it gets (`release`); a view is released by the helper that made it.
//!
//! Every misuse found at run time (an empty `Held`, a value of another type, a
//! `Held` lent mutably twice in one call) stops the process with a message naming the
//! import: nothing unwinds into Cinch. Calls are made on the caller's thread; a `Held` is
//! used on the thread that made it.

use std::any::{Any, TypeId, type_name};
use std::cell::{Cell, RefCell};
use std::fmt::Display;
use std::path::{Path, PathBuf};

/// One value the bridge holds for a Cinch program: what a `Held` points at.
pub struct Slot {
    value: Option<Box<dyn Any>>,
    kind: &'static str,
}

/// The C form of a Cinch `Held` or `Given`: a pointer to a [`Slot`].
pub type Held = *mut Slot;

/// Cinch bytes lent for the extent of a call (`with-text`, `with-bytes`): read, never kept.
struct View {
    ptr: *const u8,
    len: usize,
    text: bool,
}

impl View {
    fn bytes<'a>(&self) -> &'a [u8] {
        if self.len == 0 {
            return &[];
        }
        // SAFETY: the Cinch helper that made the view keeps its bytes alive until it
        // releases the view, after the callback that uses it returns.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

thread_local! {
    static CALL: Cell<&'static str> = const { Cell::new("") };
    static LENT: RefCell<Vec<(usize, bool)>> = const { RefCell::new(Vec::new()) };
    static ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
    static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Stop the process, naming the import being called.
#[cold]
pub fn fatal(message: impl Display) -> ! {
    let call = CALL.get();
    eprintln!("cinch-route: {}: {message}", if call.is_empty() { "(no import)" } else { call });
    std::process::abort()
}

/// Called first by every import: names it for messages and starts its lending record.
pub fn enter(symbol: &'static str) {
    CALL.set(symbol);
    LENT.with_borrow_mut(Vec::clear);
}

/// Called last by every import.
pub fn leave() {
    LENT.with_borrow_mut(Vec::clear);
    CALL.set("");
}

/// Keep `error` for the program's next `route-error`.
pub fn set_error(error: impl Display) {
    ERROR.set(Some(error.to_string()));
}

/// Hold `value` for the program.
pub fn hold<T: Any>(value: T) -> Held {
    Box::into_raw(Box::new(Slot { value: Some(Box::new(value)), kind: type_name::<T>() }))
}

/// An empty `Held`: what a call that failed or gave nothing returns.
pub fn empty() -> Held {
    Box::into_raw(Box::new(Slot { value: None, kind: "nothing" }))
}

fn slot<'a>(h: Held) -> &'a mut Slot {
    if h.is_null() {
        fatal("a null Held was passed");
    }
    // SAFETY: a non-null Held is a Slot this crate allocated and the program has not
    // released; calls run one at a time on the thread that holds it.
    unsafe { &mut *h }
}

/// Record that `h` is lent to the current call, refusing a mutable lend beside any other.
fn note(h: Held, mutable: bool) {
    LENT.with_borrow_mut(|lent| {
        let at = h as usize;
        if lent.iter().any(|&(other, m)| other == at && (m || mutable)) {
            fatal("one Held was lent twice to a call, once mutably");
        }
        lent.push((at, mutable));
    });
}

fn held_value<'a>(h: Held) -> (&'a mut Option<Box<dyn Any>>, &'static str) {
    let s = slot(h);
    (&mut s.value, s.kind)
}

fn view<'a>(h: Held) -> Option<&'a View> {
    held_value(h).0.as_deref().and_then(|v| v.downcast_ref::<View>())
}

fn mismatch(kind: &str, want: &str) -> ! {
    fatal(format!("an argument holds {kind}, not {want}"))
}

/// A `Held` argument lent to a Rust parameter.
#[diagnostic::on_unimplemented(
    message = "a `Held` cannot be lent as `{Self}`",
    note = "a `&mut [u8]` parameter is declared `Buffer` (route/held's `zeroes`), never `Held`: a `Held` may view Cinch's own bytes, which no call writes"
)]
pub trait Lend<'a>: Sized {
    fn lend(h: Held) -> Self;
}

impl<'a, T: Any> Lend<'a> for &'a T {
    fn lend(h: Held) -> Self {
        note(h, false);
        let (value, kind) = held_value(h);
        match value.as_deref() {
            Some(v) => v.downcast_ref::<T>().unwrap_or_else(|| mismatch(kind, type_name::<T>())),
            None => fatal("an argument holds nothing: it was given away, or the call that returned it failed (route-error)"),
        }
    }
}

impl<'a, T: Any> Lend<'a> for &'a mut T {
    fn lend(h: Held) -> Self {
        note(h, true);
        let (value, kind) = held_value(h);
        match value.as_deref_mut() {
            Some(v) => v.downcast_mut::<T>().unwrap_or_else(|| mismatch(kind, type_name::<T>())),
            None => fatal("an argument holds nothing: it was given away, or the call that returned it failed (route-error)"),
        }
    }
}

/// An optional parameter: an empty `Held` (`held-none`) is `None`, any other is lent as `X`.
impl<'a, X: Lend<'a>> Lend<'a> for Option<X> {
    fn lend(h: Held) -> Self {
        if is_held(h) == 0 { None } else { Some(X::lend(h)) }
    }
}

/// The bytes of a view, a `Vec<u8>`, a `String` or a `PathBuf`.
fn lent_bytes<'a>(h: Held, want: &str) -> &'a [u8] {
    note(h, false);
    let (value, kind) = held_value(h);
    let Some(v) = value.as_deref() else { fatal("an argument holds nothing: it was given away, or the call that returned it failed (route-error)") };
    if let Some(view) = v.downcast_ref::<View>() {
        view.bytes()
    } else if let Some(b) = v.downcast_ref::<Vec<u8>>() {
        b
    } else if let Some(s) = v.downcast_ref::<String>() {
        s.as_bytes()
    } else if let Some(p) = v.downcast_ref::<PathBuf>() {
        use std::os::unix::ffi::OsStrExt;
        p.as_os_str().as_bytes()
    } else {
        mismatch(kind, want)
    }
}

impl<'a> Lend<'a> for &'a [u8] {
    fn lend(h: Held) -> Self {
        lent_bytes(h, "bytes")
    }
}

impl<'a> Lend<'a> for &'a str {
    fn lend(h: Held) -> Self {
        std::str::from_utf8(lent_bytes(h, "text")).unwrap_or_else(|_| fatal("a text argument is not UTF-8"))
    }
}

impl<'a> Lend<'a> for &'a Path {
    fn lend(h: Held) -> Self {
        use std::os::unix::ffi::OsStrExt;
        Path::new(std::ffi::OsStr::from_bytes(lent_bytes(h, "a path")))
    }
}

/// A `Buffer` argument: bytes the bridge owns, lent mutably to the Rust parameter. A
/// `Buffer` is only ever a `Vec<u8>` the route made (`zeroes`) or a Rust call returned, never
/// a view of Cinch's bytes, which Cinch treats as immutable: Cinch's types keep a `Held`, and
/// so every `with-bytes` view, out of a `Buffer` parameter.
#[diagnostic::on_unimplemented(
    message = "a `Buffer` cannot be lent as `{Self}`",
    note = "a `Buffer` parameter is a `&mut [u8]` or a `&mut Vec<u8>`"
)]
pub trait LendMut<'a>: Sized {
    fn lend_mut(h: Held) -> Self;
}

fn lent_vec<'a>(h: Held) -> &'a mut Vec<u8> {
    note(h, true);
    let (value, kind) = held_value(h);
    match value.as_deref_mut() {
        Some(v) if v.is::<View>() => fatal("a view of Cinch's bytes was lent as a Buffer"),
        Some(v) => v.downcast_mut::<Vec<u8>>().unwrap_or_else(|| mismatch(kind, "a byte buffer")),
        None => fatal("an argument holds nothing: it was given away, or the call that returned it failed (route-error)"),
    }
}

impl<'a> LendMut<'a> for &'a mut [u8] {
    fn lend_mut(h: Held) -> Self {
        lent_vec(h).as_mut_slice()
    }
}

impl<'a> LendMut<'a> for &'a mut Vec<u8> {
    fn lend_mut(h: Held) -> Self {
        lent_vec(h)
    }
}

/// A `Buffer` of `n` zero bytes; an empty one, the reason kept for `route-error`, when `n` is
/// negative.
#[unsafe(export_name = "cinch_route::zeroes")]
pub extern "C" fn zeroes(n: i64) -> Held {
    match usize::try_from(n) {
        Ok(n) => hold(vec![0u8; n]),
        Err(_) => {
            set_error(format!("zeroes: a negative length, {n}"));
            empty()
        }
    }
}

/// A `Buffer` as a `Held`, to read or release it: the same pointer, read-only from then on in
/// Cinch's types.
#[unsafe(export_name = "cinch_route::buffer_held")]
pub extern "C" fn buffer_held(h: Held) -> Held {
    h
}

/// A `Given` argument: the held value, taken by the Rust parameter.
pub trait Take: Sized {
    fn take(h: Held) -> Self;
}

impl<T: Any> Take for T {
    fn take(h: Held) -> Self {
        if let Some(v) = view(h) {
            let bytes = v.bytes();
            let owned: Box<dyn Any> = if TypeId::of::<T>() == TypeId::of::<Vec<u8>>() {
                Box::new(bytes.to_vec())
            } else if TypeId::of::<T>() == TypeId::of::<String>() {
                Box::new(String::from_utf8(bytes.to_vec()).unwrap_or_else(|_| fatal("a text argument is not UTF-8")))
            } else if TypeId::of::<T>() == TypeId::of::<PathBuf>() {
                use std::os::unix::ffi::OsStrExt;
                Box::new(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
            } else {
                mismatch("lent Cinch bytes", type_name::<T>())
            };
            return *owned.downcast::<T>().unwrap_or_else(|_| unreachable!());
        }
        let (value, kind) = held_value(h);
        match value.take() {
            Some(v) => match v.downcast::<T>() {
                Ok(t) => *t,
                Err(v) => {
                    *value = Some(v);
                    mismatch(kind, type_name::<T>())
                }
            },
            None => fatal("an argument holds nothing: it was given away, or the call that returned it failed (route-error)"),
        }
    }
}

/// A Rust scalar parameter, from the machine scalar Cinch passed.
pub trait FromC<C> {
    fn from_c(c: C) -> Self;
}

/// A Rust result, as the machine scalar the Cinch declaration returns.
pub trait IntoC<C> {
    fn into_c(self) -> C;
}

/// What a result is when the call gave `None` or `Err`.
pub trait Failed {
    fn failed() -> Self;
}

macro_rules! failed {
    ($($t:ty = $v:expr),*) => { $(impl Failed for $t { fn failed() -> Self { $v } })* };
}
failed!(i64 = i64::MIN, i32 = i32::MIN, i16 = i16::MIN, i8 = i8::MIN, isize = isize::MIN,
        u64 = u64::MAX, u32 = u32::MAX, u16 = u16::MAX, u8 = u8::MAX, usize = usize::MAX,
        f64 = f64::NAN, f32 = f32::NAN);

/// Checked conversions between integer types, both ways; a value that does not fit stops
/// the process.
macro_rules! checked {
    ($c:ty: $($r:ty),*) => {$(
        impl FromC<$c> for $r {
            fn from_c(c: $c) -> Self {
                <$r>::try_from(c).unwrap_or_else(|_| fatal(format!("argument {c} does not fit {}", stringify!($r))))
            }
        }
        impl IntoC<$c> for $r {
            fn into_c(self) -> $c {
                <$c>::try_from(self).unwrap_or_else(|_| fatal(format!("result {self} does not fit {}", stringify!($c))))
            }
        }
    )*};
}
/// Same-width conversions between signed and unsigned: the bits pass as they are.
macro_rules! bits {
    ($c:ty: $($r:ty),*) => {$(
        impl FromC<$c> for $r {
            fn from_c(c: $c) -> Self { c as $r }
        }
        impl IntoC<$c> for $r {
            fn into_c(self) -> $c { self as $c }
        }
    )*};
}
macro_rules! boolean {
    ($($c:ty),*) => {$(
        impl FromC<$c> for bool {
            fn from_c(c: $c) -> Self { c != 0 }
        }
        impl IntoC<$c> for bool {
            fn into_c(self) -> $c { self as $c }
        }
    )*};
}
checked!(i64: i64, i32, i16, i8, isize, u32, u16, u8);
bits!(i64: u64, usize);
checked!(u64: u64, u32, u16, u8, usize, i32, i16, i8, isize);
bits!(u64: i64);
checked!(i32: i32, i16, i8, u16, u8, i64, isize, u32, u64, usize);
checked!(u32: u32, u16, u8, i32, i16, i8, i64, isize, u64, usize);
checked!(i16: i16, i8, u8, i32, i64, u16, u32, u64, isize, usize);
checked!(u16: u16, u8, i16, i8, i32, i64, u32, u64, isize, usize);
checked!(i8: i8, i16, i32, i64, u8, u16, u32, u64, isize, usize);
checked!(u8: u8, i8, i16, i32, i64, u16, u32, u64, isize, usize);
checked!(isize: isize, i64, i32, i16, i8, u32, u16, u8);
bits!(isize: usize);
checked!(usize: usize, u64, u32, u16, u8, i64, i32, i16, i8);
bits!(usize: isize);
boolean!(i64, u64, i32, u32, i16, u16, i8, u8, isize, usize);

/// A `char` is its Unicode scalar value; one that is not a scalar value stops the process.
macro_rules! character {
    ($($c:ty),*) => {$(
        impl FromC<$c> for char {
            fn from_c(c: $c) -> Self {
                u32::try_from(c).ok().and_then(char::from_u32).unwrap_or_else(|| fatal(format!("argument {c} is not a Unicode scalar value")))
            }
        }
        impl IntoC<$c> for char {
            fn into_c(self) -> $c { u32::from(self).into() }
        }
    )*};
}
character!(i64, u32, u64);

/// A result borrowed from an argument (`HashMap::get`'s `Option<&i64>`) converts as its value.
impl<C, S: IntoC<C> + Copy> IntoC<C> for &S {
    fn into_c(self) -> C {
        (*self).into_c()
    }
}

impl FromC<f64> for f64 {
    fn from_c(c: f64) -> Self { c }
}
impl FromC<f64> for f32 {
    fn from_c(c: f64) -> Self { c as f32 }
}
impl FromC<f32> for f32 {
    fn from_c(c: f32) -> Self { c }
}
impl FromC<f32> for f64 {
    fn from_c(c: f32) -> Self { c.into() }
}
impl IntoC<f64> for f64 {
    fn into_c(self) -> f64 { self }
}
impl IntoC<f64> for f32 {
    fn into_c(self) -> f64 { self.into() }
}
impl IntoC<f32> for f32 {
    fn into_c(self) -> f32 { self }
}
impl IntoC<f32> for f64 {
    fn into_c(self) -> f32 { self as f32 }
}

impl<C: Failed, S: IntoC<C>> IntoC<C> for Option<S> {
    fn into_c(self) -> C {
        self.map_or_else(C::failed, IntoC::into_c)
    }
}

impl<C: Failed, S: IntoC<C>, E: Display> IntoC<C> for Result<S, E> {
    fn into_c(self) -> C {
        self.map_or_else(|e| { set_error(e); C::failed() }, IntoC::into_c)
    }
}

/// Results declared `Held` or `Unit`, chosen by the result's own type: a method of a
/// `Spec` trait, implemented on [`Ret`], applies where the type matches it and is taken
/// before the `Plain` one, implemented on `&Ret` (autoref specialisation).
pub mod spec {
    use super::{Held, empty, hold, set_error};
    use std::any::Any;
    use std::cell::Cell;
    use std::fmt::Display;

    pub struct Ret<T>(Cell<Option<T>>);

    impl<T> Ret<T> {
        pub fn new(value: T) -> Self {
            Ret(Cell::new(Some(value)))
        }
        fn get(&self) -> T {
            self.0.take().expect("a result is read once")
        }
    }

    pub trait HeldSpec {
        fn held(&self) -> Held;
    }
    pub trait HeldPlain {
        fn held(&self) -> Held;
    }
    pub trait UnitSpec {
        fn unit(&self);
    }
    pub trait UnitPlain {
        fn unit(&self);
    }

    impl<T: Any, E: Display> HeldSpec for Ret<Result<T, E>> {
        fn held(&self) -> Held {
            self.get().map_or_else(|e| { set_error(e); empty() }, hold)
        }
    }
    impl<T: Any> HeldSpec for Ret<Option<T>> {
        fn held(&self) -> Held {
            self.get().map_or_else(empty, hold)
        }
    }
    impl HeldSpec for Ret<&str> {
        fn held(&self) -> Held {
            hold(self.get().to_owned())
        }
    }
    impl HeldSpec for Ret<&[u8]> {
        fn held(&self) -> Held {
            hold(self.get().to_vec())
        }
    }
    impl<T: Any + Clone> HeldSpec for Ret<&T> {
        fn held(&self) -> Held {
            hold(self.get().clone())
        }
    }
    impl<T: Any> HeldPlain for &Ret<T> {
        fn held(&self) -> Held {
            hold(self.get())
        }
    }

    /// A result declared `Buffer`: a `Vec<u8>` held as it is, anything else read as bytes
    /// (`AsRef<[u8]>`: an array, `[u8; N]`, a `String`) copied into one; `Err` and `None` an
    /// empty `Buffer`, the `Err` kept.
    pub trait BufferSpec {
        fn buffer(&self) -> Held;
    }
    pub trait BufferPlain {
        fn buffer(&self) -> Held;
    }
    impl BufferSpec for Ret<Vec<u8>> {
        fn buffer(&self) -> Held {
            hold(self.get())
        }
    }
    impl<V: AsRef<[u8]>, E: Display> BufferSpec for Ret<Result<V, E>> {
        fn buffer(&self) -> Held {
            self.get().map_or_else(|e| { set_error(e); empty() }, |v| hold(v.as_ref().to_vec()))
        }
    }
    impl<V: AsRef<[u8]>> BufferSpec for Ret<Option<V>> {
        fn buffer(&self) -> Held {
            self.get().map_or_else(empty, |v| hold(v.as_ref().to_vec()))
        }
    }
    impl<T: AsRef<[u8]>> BufferPlain for &Ret<T> {
        fn buffer(&self) -> Held {
            hold(self.get().as_ref().to_vec())
        }
    }

    impl<T, E: Display> UnitSpec for Ret<Result<T, E>> {
        fn unit(&self) {
            if let Err(e) = self.get() {
                set_error(e);
            }
        }
    }
    impl<T> UnitPlain for &Ret<T> {
        fn unit(&self) {
            drop(self.get());
        }
    }
}

/// The C type a Cinch boundary type crosses as.
#[macro_export]
macro_rules! c_type {
    (I64) => { i64 };
    (U64) => { u64 };
    (I32) => { i32 };
    (U32) => { u32 };
    (I16) => { i16 };
    (U16) => { u16 };
    (I8) => { i8 };
    (U8) => { u8 };
    (Isize) => { isize };
    (Usize) => { usize };
    (F64) => { f64 };
    (F32) => { f32 };
    (Unit) => { () };
    (Held) => { $crate::Held };
    (Given) => { $crate::Held };
    (Buffer) => { $crate::Held };
}

#[doc(hidden)]
#[macro_export]
macro_rules! rust_arg {
    (Held, $a:ident) => { $crate::Lend::lend($a) };
    (Given, $a:ident) => { $crate::Take::take($a) };
    (Buffer, $a:ident) => { $crate::LendMut::lend_mut($a) };
    ($t:ident, $a:ident) => { $crate::FromC::<$crate::c_type!($t)>::from_c($a) };
}

#[doc(hidden)]
#[macro_export]
macro_rules! rust_ret {
    (Unit, $r:ident) => {{
        use $crate::spec::{UnitPlain as _, UnitSpec as _};
        (&$crate::spec::Ret::new($r)).unit()
    }};
    (Held, $r:ident) => {{
        use $crate::spec::{HeldPlain as _, HeldSpec as _};
        (&$crate::spec::Ret::new($r)).held()
    }};
    (Given, $r:ident) => { $crate::rust_ret!(Held, $r) };
    (Buffer, $r:ident) => {{
        use $crate::spec::{BufferPlain as _, BufferSpec as _};
        (&$crate::spec::Ret::new($r)).buffer()
    }};
    ($t:ident, $r:ident) => { $crate::IntoC::<$crate::c_type!($t)>::into_c($r) };
}

/// One Rust function, callable from Cinch under `symbol`: the function `f` (a path) with
/// one argument per declared parameter, converted by its declared Cinch type `t` to the Rust
/// type `ty` (`_` when the function's own parameter type decides it).
#[macro_export]
macro_rules! rust_import {
    ($symbol:literal, $f:expr, ($($a:ident : $t:ident as $ty:ty),*) -> $r:ident) => {
        const _: () = {
            #[unsafe(export_name = $symbol)]
            pub extern "C" fn import($($a: $crate::c_type!($t)),*) -> $crate::c_type!($r) {
                $crate::enter($symbol);
                let r = ($f)($({ let v: $ty = $crate::rust_arg!($t, $a); v }),*);
                let out = $crate::rust_ret!($r, r);
                $crate::leave();
                out
            }
        };
    };
}

/// One Python callable, callable from Cinch under `symbol`: `name` is its dotted name, and
/// `roles` says how each parameter is passed (see [`py::Target`]).
#[cfg(feature = "python")]
#[macro_export]
macro_rules! python_import {
    ($symbol:literal, $name:literal, [$($role:literal),*], ($($a:ident : $t:ident),*) -> $r:ident) => {
        const _: () = {
            static TARGET: $crate::py::Target = $crate::py::Target::new($name, &[$($role),*]);
            #[unsafe(export_name = $symbol)]
            pub extern "C" fn import($($a: $crate::c_type!($t)),*) -> $crate::c_type!($r) {
                $crate::enter($symbol);
                let out = TARGET.call(|py| ::std::result::Result::Ok(::std::vec![$($crate::py::ToPy::to_py($a, py)?),*]));
                $crate::leave();
                out
            }
        };
    };
}

#[cfg(not(feature = "python"))]
#[macro_export]
macro_rules! python_import {
    ($symbol:literal, $($rest:tt)*) => {
        ::std::compile_error!(::std::concat!("the import ", $symbol, " needs the `python` feature of cinch-route in the crates manifest"));
    };
}

/// The `pypi` route: CPython embedded in the program, calls made by dotted name.
#[cfg(feature = "python")]
pub mod py {
    use super::{Failed, Held, View, hold, held_value, set_error};
    use pyo3::exceptions::{PyModuleNotFoundError, PyTypeError};
    use pyo3::prelude::*;
    use pyo3::types::{PyByteArray, PyBytes, PyDict, PyFloat, PyString, PyTuple};
    use std::sync::OnceLock;

    /// A Python callable named by its dotted name, resolved at its first call; or, for a name
    /// starting `.`, a method or attribute of the first argument, looked up at each call.
    ///
    /// `roles` has one entry per declared parameter: `""` passes it positionally, `"name"` as
    /// the keyword `name`, `"*"` spreads a sequence as positional arguments and `"**"` a
    /// mapping as keywords. A keyword given [`omit`](omit_marker) is left out, so Python's own
    /// default applies; a sequence or mapping given it adds nothing.
    pub struct Target {
        name: &'static str,
        roles: &'static [&'static str],
        object: OnceLock<Py<PyAny>>,
    }

    impl Target {
        pub const fn new(name: &'static str, roles: &'static [&'static str]) -> Self {
            Target { name, roles, object: OnceLock::new() }
        }

        /// Call it with the arguments `args` builds, and convert the result; an exception
        /// is kept for `route-error` and gives the result's failure value.
        pub fn call<R: FromPy>(&self, args: impl for<'py> FnOnce(Python<'py>) -> PyResult<Vec<Bound<'py, PyAny>>>) -> R {
            Python::attach(|py| {
                let result = (|| {
                    if let Some(method) = self.name.strip_prefix('.') {
                        let (args, kwargs) = assemble(py, self.roles, args(py)?)?;
                        return method_call(method, args, kwargs);
                    }
                    let target = match self.object.get() {
                        Some(t) => t.bind(py).clone(),
                        None => {
                            let t = resolve(py, self.name)?;
                            let _ = self.object.set(t.clone().unbind());
                            t
                        }
                    };
                    let (args, kwargs) = assemble(py, self.roles, args(py)?)?;
                    apply(&target, args, kwargs)
                })();
                match result.and_then(R::from_py) {
                    Ok(r) => r,
                    Err(e) => {
                        set_error(e);
                        R::failed()
                    }
                }
            })
        }
    }

    static OMIT: OnceLock<Py<PyAny>> = OnceLock::new();

    /// The one object `omit` holds: a keyword argument given it is left out of the call.
    pub(crate) fn omit_marker(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
        if let Some(o) = OMIT.get() {
            return Ok(o.bind(py).clone());
        }
        let o = py.import("builtins")?.getattr("object")?.call0()?;
        let _ = OMIT.set(o.clone().unbind());
        Ok(OMIT.get().map_or(o, |o| o.bind(py).clone()))
    }

    /// The positional arguments and keywords of a call, from the values of its parameters and
    /// their roles. A keyword named twice (by the declaration and by a `**` mapping) is
    /// Python's own TypeError, raised here because a dictionary cannot hold it twice.
    fn assemble<'py>(py: Python<'py>, roles: &[&str], values: Vec<Bound<'py, PyAny>>) -> PyResult<(Vec<Bound<'py, PyAny>>, Option<Bound<'py, PyDict>>)> {
        let omit_given = |values: &[Bound<'py, PyAny>]| OMIT.get().is_some_and(|o| values.iter().any(|v| v.as_ptr() == o.as_ptr()));
        if roles.iter().all(|r| r.is_empty()) && !omit_given(&values) {
            return Ok((values, None));
        }
        let omit = omit_marker(py)?;
        let (mut args, mut kwargs) = (vec![], None::<Bound<'py, PyDict>>);
        let mut put = |kwargs: &mut Option<Bound<'py, PyDict>>, key: Bound<'py, PyAny>, value: Bound<'py, PyAny>| -> PyResult<()> {
            let d = kwargs.get_or_insert_with(|| PyDict::new(py));
            if d.contains(&key)? {
                return Err(PyTypeError::new_err(format!("got multiple values for keyword argument {}", key.repr()?)));
            }
            d.set_item(key, value)
        };
        for (role, value) in roles.iter().zip(values) {
            let omitted = value.as_ptr() == omit.as_ptr();
            match *role {
                "" if omitted => return Err(PyTypeError::new_err("omit was passed as a positional argument; it leaves out a keyword argument")),
                "" => args.push(value),
                _ if omitted => {}
                "*" => {
                    for item in value.try_iter()? {
                        args.push(item?);
                    }
                }
                "**" => {
                    for item in value.call_method0("items")?.try_iter()? {
                        let (key, v) = item?.extract::<(Bound<'py, PyAny>, Bound<'py, PyAny>)>()?;
                        put(&mut kwargs, key, v)?;
                    }
                }
                name => put(&mut kwargs, PyString::new(py, name).into_any(), value)?,
            }
        }
        Ok((args, kwargs))
    }

    /// The object a dotted name names: the longest prefix that imports as a module, then
    /// attributes; when no prefix is a module, a builtin and its attributes (`int`,
    /// `str.upper`), as Python reads a bare name. A module that exists and fails to import
    /// reports its own error.
    fn resolve<'py>(py: Python<'py>, name: &str) -> PyResult<Bound<'py, PyAny>> {
        let parts: Vec<&str> = name.split('.').collect();
        let attrs = |mut object: Bound<'py, PyAny>, rest: &[&str]| -> PyResult<Bound<'py, PyAny>> {
            for attr in rest {
                object = object.getattr(*attr)?;
            }
            Ok(object)
        };
        for n in (1..=parts.len()).rev() {
            let module = parts[..n].join(".");
            match py.import(module.as_str()) {
                Ok(m) => return attrs(m.into_any(), &parts[n..]),
                Err(e) if e.is_instance_of::<PyModuleNotFoundError>(py) && n > 1 => continue,
                Err(e) if e.is_instance_of::<PyModuleNotFoundError>(py) => {
                    return match py.import("builtins")?.getattr(parts[0]) {
                        Ok(builtin) => attrs(builtin, &parts[1..]),
                        Err(_) => Err(e),
                    };
                }
                Err(e) => return Err(e),
            }
        }
        unreachable!("a name has at least one part")
    }

    /// A call of `target` with `args` and `kwargs`. With one argument and no keywords, a data
    /// descriptor (a property, a field of an extension type) is read from it; with none, a
    /// value that cannot be called is the result itself.
    fn apply<'py>(target: &Bound<'py, PyAny>, args: Vec<Bound<'py, PyAny>>, kwargs: Option<Bound<'py, PyDict>>) -> PyResult<Bound<'py, PyAny>> {
        let py = target.py();
        let kind = target.get_type();
        if kwargs.is_none() && args.len() == 1 && (kind.hasattr("__set__")? || kind.hasattr("__delete__")?) && kind.hasattr("__get__")? {
            return target.call_method1("__get__", (args[0].clone(),));
        }
        if kwargs.is_none() && args.is_empty() && !target.is_callable() {
            return Ok(target.clone());
        }
        target.call(PyTuple::new(py, args)?, kwargs.as_ref())
    }

    /// `args[0].method(*args[1:], **kwargs)`; an attribute that cannot be called, with no
    /// further arguments, is the result itself.
    fn method_call<'py>(method: &str, mut args: Vec<Bound<'py, PyAny>>, kwargs: Option<Bound<'py, PyDict>>) -> PyResult<Bound<'py, PyAny>> {
        if args.is_empty() {
            return Err(PyTypeError::new_err(format!("the method import .{method} needs its object as the first argument")));
        }
        let object = args.remove(0);
        let attr = object.getattr(method)?;
        if kwargs.is_none() && args.is_empty() && !attr.is_callable() {
            return Ok(attr);
        }
        attr.call(PyTuple::new(object.py(), args)?, kwargs.as_ref())
    }

    /// A Cinch argument as a Python object.
    pub trait ToPy {
        fn to_py<'py>(self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>>;
    }

    macro_rules! to_py {
        ($($t:ty),*) => {$(
            impl ToPy for $t {
                fn to_py<'py>(self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
                    Ok(self.into_pyobject(py)?.into_any())
                }
            }
        )*};
    }
    to_py!(i64, u64, i32, u32, i16, u16, i8, u8, isize, usize);

    impl ToPy for f64 {
        fn to_py<'py>(self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
            Ok(PyFloat::new(py, self).into_any())
        }
    }
    impl ToPy for f32 {
        fn to_py<'py>(self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
            Ok(PyFloat::new(py, self.into()).into_any())
        }
    }

    /// A held value as Python: an object as itself, a view of Cinch text as `str` and of
    /// bytes as `bytes`, a Rust string, byte vector or scalar as Python's own, and an empty
    /// `Held` as `None`, so a failed call's result fails the next call rather than the
    /// process.
    impl ToPy for Held {
        fn to_py<'py>(self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
            let (value, kind) = held_value(self);
            let Some(v) = value.as_deref() else { return Ok(py.None().into_bound(py)) };
            if let Some(o) = v.downcast_ref::<Py<PyAny>>() {
                Ok(o.bind(py).clone())
            } else if let Some(view) = v.downcast_ref::<View>() {
                if view.text {
                    let text = std::str::from_utf8(view.bytes()).map_err(|_| PyTypeError::new_err("a text argument is not UTF-8"))?;
                    Ok(PyString::new(py, text).into_any())
                } else {
                    Ok(PyBytes::new(py, view.bytes()).into_any())
                }
            } else if let Some(s) = v.downcast_ref::<String>() {
                Ok(PyString::new(py, s).into_any())
            } else if let Some(b) = v.downcast_ref::<Vec<u8>>() {
                Ok(PyBytes::new(py, b).into_any())
            } else if let Some(n) = v.downcast_ref::<i64>() {
                n.to_py(py)
            } else if let Some(x) = v.downcast_ref::<f64>() {
                x.to_py(py)
            } else {
                Err(PyTypeError::new_err(format!("a held {kind} has no Python form")))
            }
        }
    }

    /// A Python result as what the Cinch declaration returns.
    pub trait FromPy: Sized + Failed {
        fn from_py(o: Bound<'_, PyAny>) -> PyResult<Self>;
    }

    impl Failed for Held {
        fn failed() -> Self {
            super::empty()
        }
    }
    impl Failed for () {
        fn failed() -> Self {}
    }

    /// An object returned is held, `None` included.
    impl FromPy for Held {
        fn from_py(o: Bound<'_, PyAny>) -> PyResult<Self> {
            Ok(hold(o.unbind()))
        }
    }
    impl FromPy for () {
        fn from_py(_: Bound<'_, PyAny>) -> PyResult<Self> {
            Ok(())
        }
    }
    /// An integer is taken modulo 2^64, as Cinch's `I64` arithmetic wraps; `None` is the
    /// failure value.
    impl FromPy for i64 {
        fn from_py(o: Bound<'_, PyAny>) -> PyResult<Self> {
            if o.is_none() {
                return Ok(i64::failed());
            }
            match o.extract::<i64>() {
                Ok(v) => Ok(v),
                Err(_) => Ok(o.call_method1("__and__", (u64::MAX,))?.extract::<u64>()? as i64),
            }
        }
    }
    macro_rules! from_py {
        ($($t:ty),*) => {$(
            impl FromPy for $t {
                fn from_py(o: Bound<'_, PyAny>) -> PyResult<Self> {
                    if o.is_none() { Ok(<$t>::failed()) } else { o.extract::<$t>() }
                }
            }
        )*};
    }
    from_py!(u64, i32, u32, i16, u16, i8, u8, isize, usize, f64, f32);

    /// The text of a held Python object: a `str` as UTF-8, `bytes` as they are, any other
    /// object as its `str()`.
    pub(crate) fn text(o: &Py<PyAny>) -> Result<Vec<u8>, String> {
        Python::attach(|py| {
            let o = o.bind(py);
            if o.is_instance_of::<PyBytes>() {
                return o.extract::<Vec<u8>>().map_err(|e| e.to_string());
            }
            o.str().and_then(|s| Ok(s.to_str()?.as_bytes().to_vec())).map_err(|e| e.to_string())
        })
    }

    /// The bytes of a held Python object: `bytes` and `bytearray` as they are, a `str` as
    /// UTF-8, an object with `tobytes()` (a `memoryview`, a numpy array) as what that gives;
    /// any other is refused.
    pub(crate) fn bytes(o: &Py<PyAny>) -> Result<Vec<u8>, String> {
        Python::attach(|py| {
            let o = o.bind(py);
            let r = if o.is_instance_of::<PyBytes>() || o.is_instance_of::<PyByteArray>() {
                o.extract::<Vec<u8>>()
            } else if o.is_instance_of::<PyString>() {
                o.extract::<String>().map(String::into_bytes)
            } else if o.hasattr("tobytes").unwrap_or(false) {
                o.call_method0("tobytes").and_then(|b| b.extract::<Vec<u8>>())
            } else {
                Err(PyTypeError::new_err(format!("a held {} has no bytes", o.get_type().name().map_or_else(|_| "object".into(), |n| n.to_string()))))
            };
            r.map_err(|e| e.to_string())
        })
    }

    pub(crate) fn release(value: Box<dyn std::any::Any>) {
        Python::attach(|_| drop(value));
    }
}

// The route's own functions, which `route/held` imports. Each is fixed: the same in every
// bridge.

/// A view of Cinch text, `ptr` and `len` from `bytes-data` and `bytes/len-i64`.
#[unsafe(export_name = "cinch_route::view_text")]
pub extern "C" fn view_text(ptr: i64, len: i64) -> Held {
    hold(View { ptr: ptr as *const u8, len: usize::try_from(len).unwrap_or(0), text: true })
}

/// A view of Cinch bytes.
#[unsafe(export_name = "cinch_route::view_bytes")]
pub extern "C" fn view_bytes(ptr: i64, len: i64) -> Held {
    hold(View { ptr: ptr as *const u8, len: usize::try_from(len).unwrap_or(0), text: false })
}

/// Drop a held value and free its `Held`. `_alive` is a value the
/// caller computes from bytes it lent, so they stay alive until this call.
#[unsafe(export_name = "cinch_route::release")]
pub extern "C" fn release(h: Held, _alive: i64) {
    if h.is_null() {
        return;
    }
    // SAFETY: a non-null Held is a Slot this crate allocated, released once.
    let slot = unsafe { Box::from_raw(h) };
    if let Some(v) = slot.value {
        drop_value(v);
    }
}

/// Drop a held value; a Python object is dropped attached to the interpreter.
#[cfg(feature = "python")]
fn drop_value(v: Box<dyn Any>) {
    if v.is::<pyo3::Py<pyo3::PyAny>>() { py::release(v) } else { drop(v) }
}

#[cfg(not(feature = "python"))]
fn drop_value(v: Box<dyn Any>) {
    drop(v)
}

/// 1 when `h` holds a value, 0 when it is empty: its call failed or gave nothing, or its
/// value was given away.
#[unsafe(export_name = "cinch_route::is_held")]
pub extern "C" fn is_held(h: Held) -> i64 {
    // SAFETY: as in `slot`.
    i64::from(!h.is_null() && unsafe { (*h).value.is_some() })
}

/// The same `Held`, to be given away (a `Given` argument).
#[unsafe(export_name = "cinch_route::give")]
pub extern "C" fn give(h: Held) -> Held {
    h
}

/// The length of the last error kept, put in the outbox for `out_copy`, and forgotten;
/// -1 when there is none.
#[unsafe(export_name = "cinch_route::error_len")]
pub extern "C" fn error_len() -> i64 {
    match ERROR.take() {
        Some(e) => put_out(e.into_bytes()),
        None => -1,
    }
}

/// The bytes of a held Rust string, byte vector, path or view; None for any other value.
fn rust_bytes(v: &dyn Any) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    if let Some(view) = v.downcast_ref::<View>() {
        Some(view.bytes().to_vec())
    } else if let Some(s) = v.downcast_ref::<String>() {
        Some(s.clone().into_bytes())
    } else if let Some(b) = v.downcast_ref::<Vec<u8>>() {
        Some(b.clone())
    } else {
        v.downcast_ref::<PathBuf>().map(|p| p.as_os_str().as_bytes().to_vec())
    }
}

/// Put the bytes `h` holds in the outbox, read by `python` when it holds a Python object;
/// -1 when it holds none, the reason kept for `route-error` when there is one.
fn out_of(h: Held, python: fn(&dyn Any) -> Option<Result<Vec<u8>, String>>) -> i64 {
    if h.is_null() {
        return -1;
    }
    let (value, kind) = held_value(h);
    let Some(v) = value.as_deref() else { return -1 };
    match rust_bytes(v).map(Ok).or_else(|| python(v)) {
        Some(Ok(bytes)) => put_out(bytes),
        Some(Err(e)) => {
            set_error(e);
            -1
        }
        None => {
            set_error(format!("a held {kind} has no text or bytes"));
            -1
        }
    }
}

/// The length of the text a `Held` holds (a string, bytes, a path, a view, a Python
/// object's `str()`), put in the outbox for `out_copy`; -1 when it holds none.
#[unsafe(export_name = "cinch_route::text_len")]
pub extern "C" fn text_len(h: Held) -> i64 {
    out_of(h, python_text)
}

/// The length of the bytes a `Held` holds (as `text_len`, but a Python object as its bytes:
/// `bytes`, `bytearray`, a `str`'s UTF-8, `tobytes()`), put in the outbox; -1 when none.
#[unsafe(export_name = "cinch_route::bytes_len")]
pub extern "C" fn bytes_len(h: Held) -> i64 {
    out_of(h, python_bytes)
}

/// An empty `Held`: `None` to Python and to a Rust `Option` parameter.
#[unsafe(export_name = "cinch_route::none")]
pub extern "C" fn none() -> Held {
    empty()
}

/// The text of a held Python object, or None for any other value.
#[cfg(feature = "python")]
fn python_text(v: &dyn Any) -> Option<Result<Vec<u8>, String>> {
    v.downcast_ref::<pyo3::Py<pyo3::PyAny>>().map(py::text)
}

/// The bytes of a held Python object, or None for any other value.
#[cfg(feature = "python")]
fn python_bytes(v: &dyn Any) -> Option<Result<Vec<u8>, String>> {
    v.downcast_ref::<pyo3::Py<pyo3::PyAny>>().map(py::bytes)
}

#[cfg(not(feature = "python"))]
fn python_text(_: &dyn Any) -> Option<Result<Vec<u8>, String>> {
    None
}

#[cfg(not(feature = "python"))]
fn python_bytes(_: &dyn Any) -> Option<Result<Vec<u8>, String>> {
    None
}

/// `omit` (route/py): a keyword argument given it is left out of the call.
#[cfg(feature = "python")]
#[unsafe(export_name = "cinch_route::py_omit")]
pub extern "C" fn py_omit() -> Held {
    pyo3::Python::attach(|py| match py::omit_marker(py) {
        Ok(o) => hold(o.unbind()),
        Err(e) => {
            set_error(e);
            empty()
        }
    })
}

fn put_out(bytes: Vec<u8>) -> i64 {
    let n = bytes.len() as i64;
    OUT.set(bytes);
    n
}

/// Copy the outbox into the `len` bytes at `dst`, Cinch bytes the caller allocated.
#[unsafe(export_name = "cinch_route::out_copy")]
pub extern "C" fn out_copy(dst: i64, len: i64) {
    OUT.with_borrow(|out| {
        let n = out.len().min(usize::try_from(len).unwrap_or(0));
        // SAFETY: the caller passes `len` writable bytes at `dst`.
        unsafe { std::ptr::copy_nonoverlapping(out.as_ptr(), dst as *mut u8, n) };
    });
}
