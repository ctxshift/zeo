# Exercise dependency order, strict C compilation and publication through the installed CLI.
set(chain "${workspace}/archive-chain")
file(MAKE_DIRECTORY "${chain}/a/src" "${chain}/b/src" "${chain}/src/app")
configure_file("${CMAKE_CURRENT_LIST_DIR}/archive-chain.lock" "${chain}/package.lock" COPYONLY)
file(WRITE "${chain}/package.toml" [=[
manifest-version = 1
common-sources = ["src/strict.c"]

[package]
name = "archive-chain"
version = "0.1.0"
source-root = "src"

[dependencies]
a = { path = "a" }
b = { path = "b" }

[targets.app]
kind = "executable"
root-module = "app"
]=])
foreach(dependency a b)
  file(WRITE "${chain}/${dependency}/package.toml"
    "manifest-version = 1\n\n[package]\nname = \"${dependency}\"\nversion = \"0.1.0\"\nsource-root = \"src\"\n"
    "\n[native-assets.${ZEO_HOST}]\nlink-inputs = [\"src/lib${dependency}.a\"]\n")
endforeach()
file(APPEND "${chain}/b/package.toml" "\n[dependencies]\na = { path = \"../a\" }\n")
file(WRITE "${chain}/a/a.c" "int offline_a(void) { return 42; }\n")
file(WRITE "${chain}/b/b.c" "extern int offline_a(void);\nint offline_b(void) { return offline_a(); }\n")
file(WRITE "${chain}/src/strict.c" "#ifndef __STRICT_ANSI__\n#error expected strict C language mode\n#endif\n")
set(program [=[
extern C fn offline_b() -> i32;

fn main() -> i32 {
    var value: i32 = 0;
    unsafe { value = offline_b(); }
    return if value == 42 { 0 } else { 1 };
}
]=])
file(WRITE "${chain}/src/app/main.zeo" "${program}")

find_program(archiver ar REQUIRED)
foreach(dependency a b)
  set(dir "${chain}/${dependency}")
  run("archive-compile-${dependency}" "$ENV{CC}" -c "${dir}/${dependency}.c" -o "${dir}/${dependency}.o")
  run("archive-link-${dependency}" "${archiver}" rcs "${dir}/src/lib${dependency}.a" "${dir}/${dependency}.o")
endforeach()
set(manifest archive-chain/package.toml)
run(archive-dependencies "${zeo}" run "${manifest}" --locked ${native} --explain)
require_text("${evidence}/archive-dependencies.stderr" "objects 0 reused, 1 compiled; link linked")
run(archive-reuse "${zeo}" run "${manifest}" --locked ${native} --explain)
require_text("${evidence}/archive-reuse.stderr" "objects 1 reused, 0 compiled")

file(MAKE_DIRECTORY "${workspace}/occupied-output")
run_expect(output-directory 1 "${zeo}" run "${probe}" --locked --target probe ${native} -o occupied-output)
file(READ "${evidence}/output-directory.stdout" program_output)
if(program_output MATCHES "offline package")
  message(FATAL_ERROR "Program ran after output publication failed")
endif()

string(REPLACE "offline_b()" "missing_symbol()" broken "${program}")
file(WRITE "${chain}/src/app/main.zeo" "${broken}")
run_expect(link-failure 1 "${zeo}" build "${manifest}" --locked ${native})
require_text("${evidence}/link-failure.stderr" "unresolved C symbol 'missing_symbol' [E0205]")
file(WRITE "${chain}/src/app/main.zeo" "${program}")
file(APPEND "${chain}/src/strict.c" "_Static_assert(0, \"deliberate compiler failure\");\n")
run_expect(compile-failure 1 "${zeo}" build "${manifest}" --locked ${native})
require_text("${evidence}/compile-failure.stderr" "deliberate compiler failure")
require_text("${evidence}/compile-failure.stderr" "C compiler failed with exit code")

file(READ "${chain}/a/package.toml" package)
string(REPLACE "[native-assets.${ZEO_HOST}]" "[native-assets.windows-x64]" missing "${package}")
file(WRITE "${chain}/a/package.toml" "${missing}")
run_expect(missing-host-asset 1 "${zeo}" build "${manifest}" --locked ${native})
require_text("${evidence}/missing-host-asset.stderr" "package native assets are missing for the host target")
