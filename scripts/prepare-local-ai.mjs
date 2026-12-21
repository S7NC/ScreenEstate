// Build only official, commit-pinned source. No model or prebuilt runtime downloads.
// Requires Node >= 22, git, CMake >= 3.19 and the host's C/C++ toolchain.
// Tauri mapping: "local-ai-runtime/": "local-ai/". Pass resource_dir/local-ai to LocalAi.
import fs from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import { fileURLToPath } from 'node:url';
import { execFileSync } from 'node:child_process';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const manifest = JSON.parse(await fs.readFile(path.join(root, 'src-tauri/local-ai-manifest.json'), 'utf8'));
const hosts = {
  'darwin-arm64': 'aarch64-apple-darwin',
  'darwin-x64': 'x86_64-apple-darwin',
  'win32-x64': 'x86_64-pc-windows-msvc',
  'linux-x64': 'x86_64-unknown-linux-gnu',
};
const host = hosts[`${process.platform}-${process.arch}`];
const args = process.argv.slice(2);
let target = host;
let metal = process.platform === 'darwin';
for (let i = 0; i < args.length; i++) {
  if (args[i] === '--target') target = args[++i];
  else if (args[i].startsWith('--target=')) target = args[i].slice(9);
  else if (args[i] === '--no-metal') metal = false;
  else throw new Error(`Unknown option: ${args[i]}`);
}
if (!host || target !== host) throw new Error(`Use a native ${target} runner; this host supports ${host ?? 'no release target'}. Cross-compiling is intentionally unsupported.`);
if (!/^[a-f0-9]{40}$/.test(manifest.runtime.revision) || manifest.runtime.repository !== 'https://github.com/ggml-org/llama.cpp.git') throw new Error('Invalid official runtime pin');

function run(command, args, cwd = root, capture = false) {
  try {
    return execFileSync(command, args, { cwd, stdio: capture ? 'pipe' : 'inherit', encoding: 'utf8', windowsHide: true });
  } catch (error) {
    throw new Error(`${command} failed. Install CMake and the native C/C++ build tools on the build machine, then retry. ${error.message}`);
  }
}
run('cmake', ['--version']);
run('git', ['--version']);
const buildRoot = path.join(root, 'src-tauri/target/local-ai', target);
const source = path.join(buildRoot, `source-${manifest.runtime.revision}`);
const build = path.join(buildRoot, metal ? 'build-metal' : 'build-cpu');
const stage = path.join(root, 'src-tauri/local-ai-runtime');
await fs.mkdir(source, { recursive: true });
// Re-fetch and verify the full object ID, not a mutable tag or branch.
run('git', ['init', '--quiet'], source);
if (run('git', ['status', '--porcelain', '--untracked-files=all'], source, true).trim()) throw new Error('Runtime source has unexpected modifications; use a clean generated source directory before rebuilding');
run('git', ['fetch', '--depth=1', manifest.runtime.repository, manifest.runtime.revision], source);
run('git', ['checkout', '--detach', 'FETCH_HEAD'], source);
if (run('git', ['rev-parse', 'HEAD'], source, true).trim() !== manifest.runtime.revision) throw new Error('llama.cpp commit verification failed');
if (run('git', ['status', '--porcelain', '--untracked-files=all'], source, true).trim()) throw new Error('Runtime source has unexpected modifications; remove src-tauri/target/local-ai and retry');

const options = [
  '-DCMAKE_BUILD_TYPE=Release', '-DBUILD_SHARED_LIBS=OFF',
  '-DLLAMA_BUILD_TESTS=OFF', '-DLLAMA_BUILD_EXAMPLES=OFF', '-DLLAMA_BUILD_SERVER=ON',
  '-DLLAMA_OPENSSL=OFF', '-DGGML_NATIVE=OFF', '-DGGML_BACKEND_DL=OFF',
  '-DGGML_OPENMP=OFF', '-DGGML_BLAS=OFF', '-DGGML_CUDA=OFF', '-DGGML_VULKAN=OFF',
  '-DGGML_RPC=OFF', '-DGGML_LLAMAFILE=OFF', '-DGGML_CPU_KLEIDIAI=OFF',
  `-DGGML_METAL=${metal ? 'ON' : 'OFF'}`, '-DGGML_METAL_EMBED_LIBRARY=ON',
];
if (process.arch === 'x64') {
  for (const feature of ['SSE42', 'AVX', 'AVX2', 'AVX_VNNI', 'AVX512', 'AVX512_VBMI', 'AVX512_VNNI', 'AVX512_BF16', 'FMA', 'F16C', 'BMI2']) options.push(`-DGGML_${feature}=OFF`);
  if (process.platform !== 'win32') options.push('-DCMAKE_C_FLAGS=-march=x86-64 -mtune=generic', '-DCMAKE_CXX_FLAGS=-march=x86-64 -mtune=generic');
}
if (process.platform === 'win32') options.push('-A', 'x64', '-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded$<$<CONFIG:Debug>:Debug>');
if (process.platform === 'darwin') options.push(`-DCMAKE_OSX_ARCHITECTURES=${process.arch === 'arm64' ? 'arm64' : 'x86_64'}`, '-DCMAKE_OSX_DEPLOYMENT_TARGET=11.0');
run('cmake', ['-S', source, '-B', build, ...options]);
run('cmake', ['--build', build, '--config', 'Release', '--target', 'llama-server', '--parallel', String(Math.min(os.availableParallelism(), 6))]);
const executable = process.platform === 'win32' ? 'llama-server.exe' : 'llama-server';
const output = path.join(build, 'bin', ...(process.platform === 'win32' ? ['Release'] : []));
await fs.rm(stage, { recursive: true, force: true });
await fs.mkdir(stage, { recursive: true });
await fs.copyFile(path.join(output, executable), path.join(stage, executable));
await fs.chmod(path.join(stage, executable), 0o755);
// Static ggml/llama and embedded Metal leave only OS libraries/frameworks at runtime.
if (process.platform === 'darwin') {
  const deps = run('otool', ['-L', path.join(stage, executable)], root, true);
  if (deps.split('\n').slice(1).some(line => line.trim() && !/^\s*\/(usr\/lib|System\/Library)\//.test(line))) throw new Error(`Unexpected non-system runtime dependency:\n${deps}`);
  // Tauri does not discover executables inside resources as nested code. Sign
  // before the outer bundle is sealed, using its identity (ad-hoc by default).
  const identity = process.env.APPLE_SIGNING_IDENTITY || '-';
  run('codesign', ['--force', '--sign', identity, '--options', 'runtime', identity === '-' ? '--timestamp=none' : '--timestamp', path.join(stage, executable)]);
  run('codesign', ['--verify', '--strict', path.join(stage, executable)]);
}
if (process.platform === 'linux') {
  const deps = run('ldd', [path.join(stage, executable)], root, true);
  if (/not found|lib(ggml|llama|gomp|omp)/.test(deps)) throw new Error(`Unexpected runtime dependency:\n${deps}`);
}
await fs.writeFile(path.join(stage, 'runtime.json'), JSON.stringify({ revision: manifest.runtime.revision, target, metal }, null, 2) + '\n');
await fs.copyFile(path.join(source, 'LICENSE'), path.join(stage, 'LICENSE-llama.cpp'));
await fs.cp(path.join(source, 'licenses'), path.join(stage, 'licenses'), { recursive: true });
const licenses = run(path.join(stage, executable), ['--license'], stage, true);
await fs.writeFile(path.join(stage, 'THIRD-PARTY-NOTICES.txt'), licenses);
run(path.join(stage, executable), ['--version'], stage);
console.log(`Local AI resource stage: ${stage}\nTauri resources: {"local-ai-runtime/": "local-ai/"}\nRuntime directory: resource_dir.join("local-ai")`);
