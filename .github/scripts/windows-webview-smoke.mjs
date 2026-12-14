import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

const executable = resolve(process.argv[2]);
const fixture = await mkdtemp(join(tmpdir(), "gitmage-webview-"));
const portProbe = createServer().listen(0, "127.0.0.1");
await once(portProbe, "listening");
const { port } = portProbe.address();
await new Promise((resolve, reject) => portProbe.close((error) =>
  error ? reject(error) : resolve()));

const app = spawn(executable, {
  stdio: "inherit",
  env: {
    ...process.env,
    WEBVIEW2_USER_DATA_FOLDER: join(fixture, "webview"),
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:
      `--remote-debugging-address=127.0.0.1 --remote-debugging-port=${port}`,
  },
});
const appClosed = new Promise((resolve) => app.once("close", resolve));
let appError;
app.on("error", (error) => { appError = error; });

let connection;
let targetSummary = [];
let probeError;
try {
  const deadline = Date.now() + 45_000;
  while (Date.now() < deadline) {
    if (appError) throw appError;
    if (app.exitCode !== null) throw new Error(`GitMage exited with code ${app.exitCode}`);
    const targets = await fetch(`http://127.0.0.1:${port}/json/list`, {
      signal: AbortSignal.timeout(1_000),
    }).then(async (response) => {
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      const result = await response.json();
      if (!Array.isArray(result)) throw new Error("Expected a list of WebView2 targets");
      probeError = undefined;
      return result;
    }).catch((error) => {
      probeError = `${error.message}${error.cause?.code ? ` (${error.cause.code})` : ""}`;
      return [];
    });
    if (targets.length) targetSummary = targets.map(({ type, url }) => ({ type, url }));

    const page = targets.find((target) =>
      target.type === "page" && URL.canParse(target.url) &&
      new URL(target.url).hostname === "tauri.localhost" && target.webSocketDebuggerUrl);
    if (page) {
      connection = new WebSocket(page.webSocketDebuggerUrl);
      break;
    }
    await delay(250);
  }
  if (!connection) {
    throw new Error(
      `The GitMage window never appeared in WebView2. Targets: ${JSON.stringify(targetSummary)}. ` +
      `Last DevTools probe: ${probeError ?? "connected"}`,
    );
  }

  const result = await new Promise((resolve, reject) => {
    const watchdog = setTimeout(() => reject(new Error("WebView2 app startup timed out")), 15_000);
    function finish(callback, result) {
      clearTimeout(watchdog);
      callback(result);
    }
    connection.addEventListener("error", () =>
      finish(reject, new Error("Unable to communicate with WebView2")), { once: true });
    connection.addEventListener("message", (event) => {
      const { id, error, result } = JSON.parse(event.data);
      if (id !== 1) return;
      if (error || result?.exceptionDetails) {
        const detail = error?.message ?? result.exceptionDetails.exception?.description;
        finish(reject, new Error(detail ?? "WebView2 script failed"));
        return;
      }
      finish(resolve, result?.result?.value);
    });
    connection.addEventListener("open", () => {
      connection.send(JSON.stringify({
        id: 1,
        method: "Runtime.evaluate",
        params: {
          awaitPromise: true,
          returnByValue: true,
          expression: `(async () => {
            const deadline = Date.now() + 10000;
            while (!document.querySelector(".app__workspace .empty__cta")) {
              if (Date.now() >= deadline) throw new Error("The welcome screen did not render");
              await new Promise(resolve => setTimeout(resolve, 100));
            }
            const repositories = await window.__TAURI_INTERNALS__.invoke("list_repos");
            if (!Array.isArray(repositories) || repositories.length !== 0) {
              throw new Error("Expected an empty repository registry in the isolated profile");
            }
            return "GitMage rendered in WebView2 and loaded its repository registry";
          })()`,
        },
      }));
    }, { once: true });
  });
  if (typeof result !== "string") throw new Error("WebView2 returned no result");
  console.log(result);
} finally {
  connection?.close();
  app.kill();
  await appClosed;
  await rm(fixture, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
}
