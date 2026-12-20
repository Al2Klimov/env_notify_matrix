use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=wrapper.h");

    let mut builder = bindgen::Builder::default()
        .header("wrapper.h")
        .allowlist_function("curl_.*")
        .allowlist_type("CURL.*")
        .allowlist_var("CURL.*")
        .allowlist_function("json_.*")
        .allowlist_type("json_.*")
        .allowlist_var("JSON_.*")
        .allowlist_function("sodium_init")
        .allowlist_function("randombytes_buf")
        .allowlist_function("crypto_hash_sha256")
        .prepend_enum_name(false)
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()));

    for lib in ["libcurl", "jansson", "libsodium"] {
        let library = pkg_config::Config::new()
            .probe(lib)
            .unwrap_or_else(|err| panic!("{lib} not found via pkg-config: {err}"));

        for path in library.include_paths {
            builder = builder.clang_arg(format!("-I{}", path.display()));
        }
    }

    let bindings = builder.generate().expect("unable to generate bindings");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());

    bindings
        .write_to_file(out.join("bindings.rs"))
        .expect("unable to write bindings");
}
