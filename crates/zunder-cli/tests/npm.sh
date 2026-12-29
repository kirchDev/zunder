set -eu
export npm_config_offline=true npm_config_ignore_scripts=true npm_config_cache="$PWD/cache"
for dir in out/npm/*; do npm pack "./$dir" --ignore-scripts --offline; done
mkdir 'npm consumer'
cd 'npm consumer'
npm install --ignore-scripts --offline --no-audit --no-fund ../*.tgz
bin=node_modules/.bin/demo
native=node_modules/@kirchdev/demo-linux-x64/bin/demo
cmp "$native" ../out/npm/linux-x64/bin/demo
chmod 644 "$native"
code=0
echo input | "$bin" 'one two' '*' > result 2>diagnostic || code=$?
test "$code" = 7 && test -x "$native"
grep -Fx "one two|*|$PWD/$bin" result
grep -Fx input result
grep -Fx message diagnostic
fails(){
  if node "$@" > result 2> diagnostic; then exit 1; fi
  test ! -s result
  grep -i "$reason" diagnostic
}
reason=unsupported
fails --input-type=module -e 'Object.defineProperty(process,"arch",{value:"s390x"});await import("./node_modules/demo/bin/demo.mjs")'
reason='no npm package'
fails --input-type=module -e 'Object.defineProperty(process,"arch",{value:"arm64"});await import("./node_modules/demo/bin/demo.mjs")'
mv node_modules/@kirchdev/demo-linux-x64 saved
reason="optional dependencies"
fails "$bin"
mv saved node_modules/@kirchdev/demo-linux-x64
nativePkg=node_modules/@kirchdev/demo-linux-x64/package.json
cp "$nativePkg" good
for invalid in wrong-name 9.0.0; do
  sed "s/demo-linux-x64/$invalid/" good > "$nativePkg"
  if test "$invalid" = 9.0.0; then sed 's/0.1.0/9.0.0/' good > "$nativePkg"; fi
  reason=expected
  fails "$bin"
done
cp good "$nativePkg"
printf '#!/bin/sh\nkill -TERM $$\n' > "$native"
node -e 'const r=require("child_process").spawnSync(process.argv[1]);require("assert").strictEqual(r.signal,"SIGTERM")' "$bin"
printf '#!/bin/sh\ntrap "exit 42" INT\necho ready\nwhile :; do :; done\n' > "$native"
node -e '
const child=require("child_process").spawn(process.argv[1],[],{detached:true});
const timeout=setTimeout(()=>process.kill(-child.pid,"SIGKILL"),3000);
child.stdout.once("data",()=>process.kill(-child.pid,"SIGINT"));
child.on("exit",code=>{clearTimeout(timeout);require("assert").strictEqual(code,42)})' "$bin"
printf '#!/missing-interpreter\n' > "$native"
chmod 711 "$native"
reason=ENOENT
fails "$bin"
test "$(stat -c %a "$native")" = 711
# Keep the interpreter path intact when the working directory contains spaces.
printf '#!./denied\n' > "$native"
touch denied
chmod 644 denied "$native"
reason=EACCES
fails "$bin"
test -x "$native"
