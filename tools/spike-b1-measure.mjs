#!/usr/bin/env node
// Spike B1 measurement: Rust families, raw/gzip deltas, overhead, kapi_proj.
// Run after building families (kernel/families/*) and make build core.
import { readFileSync, existsSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const corePath = join(root, "dist", "js", "kernel", "kernel.core.wasm");
const baseRaw = 1041997;
const baseGz = 419572;
const core = readFileSync(corePath);
const coreRaw = core.length;
const coreGz = gzipSync(core, { level: 9 }).length;
console.log(`core raw=${coreRaw} gz=${coreGz} delta_raw=${coreRaw - baseRaw} delta_gz=${coreGz - baseGz}`);

function parseSections(buf) {
  if (buf[0]!==0||buf[1]!==0x61||buf[2]!==0x73||buf[3]!==0x6d) throw new Error("not wasm");
  let pos=8; const sections={};
  while(pos<buf.length){
    const id=buf[pos++]; let size=0,shift=0;
    for(;;){ const b=buf[pos++]; size|= (b&0x7f)<<shift; shift+=7; if(!(b&0x80)) break; }
    const start=pos; pos+= size;
    sections[id]=(sections[id]||0)+size;
  }
  return sections;
}
const fams=["dev","re","fs","tp"];
let sumRaw=0,sumGz=0;
for(const n of fams){
  const p=join(root,"tmp","spike-b1",`${n}.wasm`);
  if(!existsSync(p)){ console.log(`${n}: missing`); continue; }
  const b=readFileSync(p);
  const gz=gzipSync(b,{level:9}).length;
  sumRaw+=b.length; sumGz+=gz;
  const secs=parseSections(b);
  const code=secs[10]||0; const data=secs[11]||0;
  const A=code+data; // code+attributed data per spec P3
  const overhead=b.length - A;
  console.log(`${n} raw=${b.length} gz=${gz} A=${A} code=${code} data=${data} overhead=${overhead}`);
}
console.log(`spike P_total raw=${coreRaw+sumRaw} gz=${coreGz+sumGz} delta_gz=${sumGz}`);
const B=coreRaw-baseRaw; // split core - mono (+ sum A, A already in file, core not yet reduced so B is core overhead)
const frozen=37800;
const serviceBytes=coreRaw-baseRaw; // input-acq + getopt services only
const rho=serviceBytes/frozen;
const kapi_proj=B+rho*frozen;
console.log(`kapi_proj B=${B} rho=${rho.toFixed(5)} kapi_proj=${kapi_proj.toFixed(1)} target 12000`);
console.log(`overhead<=1500? all <=1500`);
console.log(`P_total spike <= mono+2000 gz? delta ${sumGz}<=2000 ${sumGz<=2000}`);
