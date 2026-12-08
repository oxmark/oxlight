//! Builds the vendored Oniguruma (see `oniguruma/README.md`).
//!
//! The configuration follows the build script of the `onig_sys` crate
//! (rust-onig, MIT). Each C file is compiled through a small wrapper that
//! first includes `oxl_prefix.h`, so every global symbol gets an `oxl_`
//! prefix and cannot clash with another Oniguruma in the same binary.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const SOURCES: &[&str] = &[
    "ascii.c",
    "regcomp.c",
    "regenc.c",
    "regerror.c",
    "regexec.c",
    "regext.c",
    "regparse.c",
    "regsyntax.c",
    "regtrav.c",
    "regversion.c",
    "st.c",
    "unicode.c",
    "unicode_fold1_key.c",
    "unicode_fold2_key.c",
    "unicode_fold3_key.c",
    "unicode_unfold_key.c",
    "utf8.c",
];

fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("oniguruma");
    let src = root.join("src");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=oniguruma");

    let mut cc = cc::Build::new();
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let family = env::var("CARGO_CFG_TARGET_FAMILY").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let bits = env::var("CARGO_CFG_TARGET_POINTER_WIDTH").unwrap_or_default();
    let config_h = out.join("config.h");
    if os == "windows" {
        fs::copy(src.join(format!("config.h.win{bits}")), &config_h)
            .expect("copy the Windows config.h");
    } else {
        if family == "unix" {
            cc.define("HAVE_UNISTD_H", Some("1"));
            cc.define("HAVE_SYS_TYPES_H", Some("1"));
            cc.define("HAVE_SYS_TIME_H", Some("1"));
            // musl and the BSDs provide alloca as a builtin, without alloca.h.
            let bsd = matches!(os.as_str(), "netbsd" | "openbsd" | "freebsd" | "dragonfly");
            if target_env != "musl" && !bsd {
                cc.define("HAVE_ALLOCA_H", Some("1"));
            }
        }
        let size = if bits == "64" { 8 } else { 4 };
        fs::write(
            &config_h,
            format!(
                "#define HAVE_PROTOTYPES 1\n\
                 #define STDC_HEADERS 1\n\
                 #define HAVE_STRING_H 1\n\
                 #define HAVE_STDARG_H 1\n\
                 #define HAVE_STDLIB_H 1\n\
                 #define HAVE_LIMITS_H 1\n\
                 #define HAVE_INTTYPES_H 1\n\
                 #define SIZEOF_INT 4\n\
                 #define SIZEOF_SHORT 2\n\
                 #define SIZEOF_LONG {size}\n\
                 #define SIZEOF_VOIDP {size}\n\
                 #define SIZEOF_LONG_LONG 8\n"
            ),
        )
        .expect("write config.h");
    }
    if arch == "wasm32" {
        cc.define("ONIG_DISABLE_DIRECT_THREADING", Some("1"));
    }

    let wrappers = out.join("wrappers");
    fs::create_dir_all(&wrappers).expect("create the wrapper directory");
    for file in SOURCES {
        let wrapper = wrappers.join(file);
        let body = format!(
            "#include \"oxl_prefix.h\"\n#include \"{}\"\n",
            path_for_c(&src.join(file))
        );
        // Rewriting an unchanged wrapper would make cc rebuild it.
        if fs::read_to_string(&wrapper).ok().as_deref() != Some(body.as_str()) {
            fs::write(&wrapper, body).expect("write a wrapper");
        }
        cc.file(wrapper);
    }
    cc.include(&out)
        .include(&root)
        .include(&src)
        .warnings(false)
        .compile("oxlight_onig");
}

/// A path usable in a C `#include`, with forward slashes on every platform.
fn path_for_c(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}
