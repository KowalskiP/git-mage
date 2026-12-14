import { spawn } from "node:child_process";
import { readFile, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as delay } from "node:timers/promises";

const setting = "ci.webview_smoke";
const sentinel = "rendered-and-loaded";
const [argument] = process.argv.slice(2);

if (argument === "--prepare") {
  const script = `
(async () => {
  const invoke = (command, args) => window.__TAURI_INTERNALS__.invoke(command, args);
  for (let attempt = 0; attempt < 400; attempt++) {
    if (window.__TAURI_INTERNALS__ && document.querySelector(".app__workspace .empty__cta")) {
      try {
        const repositories = await invoke("list_repos");
        if (!Array.isArray(repositories) || repositories.length !== 0) {
          throw new Error("Expected an empty repository registry in the isolated profile");
        }
        await invoke("set_setting", { key: ${JSON.stringify(setting)}, value: ${JSON.stringify(sentinel)} });
      } catch (error) {
        await invoke("set_setting", { key: ${JSON.stringify(setting)}, value: "error: " + error });
      }
      return;
    }
    await new Promise(resolve => setTimeout(resolve, 100));
  }
})();
`;
  const html = await readFile("dist/index.html", "utf8");
  if (!html.includes("</body>")) throw new Error("Missing body in built GitMage page");
  await writeFile("dist/index.html", html.replace("</body>", '<script src="./windows-ci-smoke.js" defer></script></body>'));
  await writeFile("dist/windows-ci-smoke.js", script);
} else {
  const id = process.env.GITMAGE_CI_IDENTIFIER;
  if (!id?.startsWith("dev.gitmage.ci-")) throw new Error("Missing isolated GitMage CI identifier");
  const database = join(process.env.APPDATA, id, "gitmage.sqlite");
  const app = spawn(resolve(argument), { stdio: "inherit" });
  const appClosed = new Promise((resolve) => app.once("close", resolve));
  let appError;
  let databaseOpened = false;
  app.on("error", (error) => { appError = error; });

  function smokeResult() {
    let db;
    try {
      db = new DatabaseSync(database, { readOnly: true });
      databaseOpened = true;
      return db.prepare("SELECT value FROM settings WHERE key = ?").get(setting)?.value;
    } catch (error) {
      if (error.code !== "ERR_SQLITE_ERROR") throw error;
      return undefined;
    } finally {
      db?.close();
    }
  }

  try {
    const deadline = Date.now() + 60_000;
    while (Date.now() < deadline) {
      if (appError) throw appError;
      if (app.exitCode !== null) throw new Error(`GitMage exited with code ${app.exitCode}`);
      const result = smokeResult();
      if (result === sentinel) {
        console.log("GitMage rendered in WebView2 and loaded its repository registry");
        break;
      }
      if (result) throw new Error(result);
      await delay(250);
    }
    if (smokeResult() !== sentinel) {
      throw new Error(`WebView2 startup did not complete (profile database opened: ${databaseOpened})`);
    }
  } finally {
    app.kill();
    await appClosed;
  }
}
