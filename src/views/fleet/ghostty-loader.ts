// Load ghostty-web's VT WASM directly from a build-time inlined base64 string without calling fetch().
// Lattice's strict `connect-src: ipc: http://ipc.localhost` CSP blocks fetch("data:..."), so
// ghostty-web's built-in `init()` fails with `TypeError: Load failed` in WebKit.
import { Ghostty } from "ghostty-web";
import wasmBase64 from "virtual:ghostty-vt-wasm-b64";
import { decodeBase64 } from "../../ipc/fleet";

let sharedGhostty: Promise<Ghostty> | null = null;

async function instantiateGhostty(): Promise<Ghostty> {
  const bytes = decodeBase64(wasmBase64);
  const buffer = new ArrayBuffer(bytes.byteLength);
  new Uint8Array(buffer).set(bytes);
  const module = await WebAssembly.compile(buffer);

  let instance: WebAssembly.Instance | null = null;
  instance = await WebAssembly.instantiate(module, {
    env: {
      log: (ptr: number, len: number) => {
        const mem = instance?.exports.memory;
        if (mem instanceof WebAssembly.Memory) {
          const slice = new Uint8Array(mem.buffer, ptr, len);
          console.log("[ghostty-vt]", new TextDecoder().decode(slice));
        }
      },
    },
  });
  return new Ghostty(instance);
}

/** Return a cached `Ghostty` WASM instance loaded with zero `fetch()` calls. */
export function loadGhostty(): Promise<Ghostty> {
  if (!sharedGhostty) {
    sharedGhostty = instantiateGhostty().catch((err) => {
      sharedGhostty = null;
      throw err;
    });
  }
  return sharedGhostty;
}
