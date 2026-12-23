#!/usr/bin/env bash
# Exercise release verification, failed fallback and successful fallback without network access.
set -euo pipefail
root="$(cd -- "$(dirname -- "$0")/.." && pwd)"
fixture="$(mktemp -d)"
trap 'rm -rf -- "$fixture"' EXIT
mkdir "$fixture/mock" "$fixture/bin"
cp "$root/install.sh" "$fixture/install.sh"
cat > "$fixture/asset" <<'BIN'
#!/usr/bin/env bash
printf 'fixture release\n'
BIN
sha256sum "$fixture/asset" > "$fixture/checksum"
cp "$fixture/asset" "$fixture/original"
cat > "$fixture/mock/curl" <<'MOCK'
#!/usr/bin/env bash
set -euo pipefail
while (($#)); do
  case "$1" in
    -o) output="$2"; shift 2 ;;
    https://*) url="$1"; shift ;;
    *) shift ;;
  esac
done
if [[ "$url" == *.sha256 ]]; then cp "$YUBI_TEST_FIXTURE/checksum" "$output"; else cp "$YUBI_TEST_FIXTURE/asset" "$output"; fi
MOCK
cat > "$fixture/mock/cargo" <<'MOCK'
#!/usr/bin/env bash
set -euo pipefail
[[ "${YUBI_TEST_BUILD:-}" == success ]] || exit 1
while (($#)); do
  if [[ "$1" == --root ]]; then
    mkdir -p "$2/bin"
    cp "$YUBI_TEST_FIXTURE/original" "$2/bin/yubi"
    chmod +x "$2/bin/yubi"
    exit 0
  fi
  shift
done
exit 1
MOCK
chmod +x "$fixture/mock/curl" "$fixture/mock/cargo"
export PATH="$fixture/mock:$PATH"
export YUBI_INSTALL_DIR="$fixture/bin" YUBI_TEST_FIXTURE="$fixture"
bash "$fixture/install.sh"
cmp "$fixture/original" "$fixture/bin/yubi"
[[ -x "$fixture/bin/yubi" ]]
printf '%064d\n' 0 > "$fixture/checksum"
printf 'bad payload' > "$fixture/asset"
if bash "$fixture/install.sh"; then printf 'Expected invalid release and failed build to fail\n' >&2; exit 1; fi
cmp "$fixture/original" "$fixture/bin/yubi"
YUBI_TEST_BUILD=success bash "$fixture/install.sh"
cmp "$fixture/original" "$fixture/bin/yubi"
printf 'Installer regression tests passed.\n'
