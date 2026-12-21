# Low-level Rust: unsafe, FFI, embedded

## Most often wrong

- **A `// SAFETY:` comment that says "this is safe".** It has to answer every point of the function's `# Safety` section.
- **Edge sizes.** Zero-sized types, zero capacity and an overflow in `len * size` break hand-written containers.
- **A panic in the middle.** `clone`, `drop` or a closure from the caller can panic. The value must not be dropped twice after that.
- **`unsafe impl Send` or `Sync` without a bound on `T`.**
- **Trusting tests.** Undefined behaviour passes tests. Run Miri.

## Do you need unsafe at all?

Mostly not. Check first: `split_at_mut` and `get_disjoint_mut` for two mutable parts, `bytemuck` or `zerocopy` for bytes to structs, `OnceLock` and `LazyLock` for globals, `chunks_exact` and iterators for speed. If the reason is speed, measure the safe version first.

Put `#![forbid(unsafe_code)]` in crates that need none.

## Rules for each unsafe block

1. Keep it small: one operation, one block.
2. Write `// SAFETY:` above it and answer every point of the function's `# Safety` section. "This is safe" is not an answer; "`i < self.len`, checked two lines above" is.
3. Wrap it in a safe function that no caller can misuse. If a caller can break it, the function itself must be `unsafe fn` with a `# Safety` section.
4. Everything in the module that can change the fields the comment relies on is part of the proof. Keep those fields private.
5. Run it under Miri: `rustup +nightly component add miri`, then `cargo +nightly miri test`. It finds undefined behaviour that tests pass over.

```rust
/// The first `N` bytes, without a copy.
pub fn head<const N: usize>(bytes: &[u8]) -> Option<&[u8; N]> {
    if bytes.len() < N {
        return None;
    }
    // SAFETY: the slice has at least N bytes, checked above. `[u8; N]` has the
    // alignment of `u8`, and the result borrows `bytes`, so it cannot outlive it.
    Some(unsafe { &*bytes.as_ptr().cast::<[u8; N]>() })
}
assert_eq!(head::<2>(b"abc"), Some(b"ab"));
assert_eq!(head::<2>(b"a"), None);
// The standard library already has this one: `bytes.first_chunk::<2>()`.
```

## Undefined behaviour that looks harmless

- Two `&mut` to the same data, even if you use only one of them.
- `&mut T` made from `&T`. Only `UnsafeCell` (`Cell`, `Mutex`, atomics) allows a change behind a shared reference.
- A reference to memory that is not initialised, not aligned, or null. For raw memory use `MaybeUninit`, `&raw const`, `&raw mut` and `read_unaligned`.
- A `bool` that is not 0 or 1, an enum with an unknown value, a `str` that is not UTF-8.
- `static mut`. Use an atomic, a `Mutex` or `OnceLock`.
- `transmute` between types without `#[repr(C)]` or `#[repr(transparent)]`; the compiler chooses the field order.
- A pointer into a `Vec` that grows afterwards.
- `unsafe impl Send` or `Sync` to silence an error. It is a claim about every use of the type from other threads.

## FFI

In edition 2024 write `unsafe extern "C" { ... }` and `#[unsafe(no_mangle)]`.

```rust
use std::ffi::{CStr, c_char, c_int};

/// Length of a C string in characters, or -1 for a null pointer or text that is not UTF-8.
///
/// # Safety
/// `text` must be null or point to a string that ends with NUL and does not
/// change during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn text_chars(text: *const c_char) -> c_int {
    if text.is_null() {
        return -1;
    }
    // SAFETY: not null, checked above; the rest is the caller's promise.
    let text = unsafe { CStr::from_ptr(text) };
    text.to_str()
        .ok()
        .and_then(|s| c_int::try_from(s.chars().count()).ok())
        .unwrap_or(-1)
}
// SAFETY: a C string literal always ends with NUL.
assert_eq!(unsafe { text_chars(c"héllo".as_ptr()) }, 5);
// SAFETY: null is allowed.
assert_eq!(unsafe { text_chars(std::ptr::null()) }, -1);
```

- A panic that reaches an `extern "C"` border aborts the process. Wrap the body in `std::panic::catch_unwind` if the host must survive.
- Memory goes back to the side that allocated it. For each `into_raw` export a matching `_free` function.
- `CString::new(s).unwrap().as_ptr()` in one expression leaves a dangling pointer. Keep the `CString` in a variable.
- Structs and enums that cross the border need `#[repr(C)]`. Never take a C enum as a Rust enum: C may send any number. Take an integer and match on it.
- Generate bindings: `bindgen` for C to Rust, `cbindgen` for Rust to C, `cxx` for C++, `pyo3` for Python, `napi-rs` for Node, `uniffi` for Kotlin and Swift.

## no_std and embedded

- `#![no_std]` leaves `core`; add `alloc` only if there is an allocator. Use `heapless` for fixed-size collections.
- `cargo check --target thumbv7em-none-eabihf` (or your target) is the real check. On the host, std may slip in through a dependency's default features; use `default-features = false`.
- Keep the logic in a crate without hardware access and test it on the host. Write drivers against `embedded-hal` 1.0 traits, so that a mock can take the place of the chip.
- Async on microcontrollers: `embassy`. Interrupt-driven with priorities: `rtic`.
- Share data with interrupts through atomics or `critical_section::Mutex<RefCell<_>>`, not `static mut`.
- Registers: use the PAC or HAL crate of the chip. By hand, only `read_volatile` and `write_volatile`.
- Integer overflow wraps in release. Timer differences want `wrapping_sub`; sizes want `checked_`.
- Panics cost flash and stop the device. Choose the handler on purpose (`panic-probe` while developing, reset or halt in the field) and avoid indexing in interrupt code.
- Watch the stack: large arrays belong in a `static` (`static_cell::StaticCell`). `flip-link` turns a stack overflow into a fault instead of silent corruption.
