// ---
// description = "a Rust #[link_section = \".init_array\"] static runs before the entry"
// expected = "VERIFICATION FAILED"
// entry = "harness"
// esbmc_skip = "--esbmc rejects constructors, which ESBMC does not run"
// ---

extern "C" {
    fn __CPROVER_assert(cond: bool, descr: *const i8);
}

static mut ARMED: bool = false;

extern "C" fn arm() {
    unsafe { ARMED = true };
}

#[used]
#[unsafe(link_section = ".init_array")]
static INIT: extern "C" fn() = arm;

#[no_mangle]
pub unsafe extern "C" fn harness() -> i32 {
    __CPROVER_assert(!ARMED, b"init_array ran\0".as_ptr().cast());
    0
}
