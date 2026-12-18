// L16b oracle fixture. Bind only during this suite. A port conflict must fail the run.
import { createServer } from "node:http";
import { once } from "node:events";

export const origin = "http://127.0.0.1:47301";
export async function startFixture() {
  const server = createServer(async (req, res) => {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const body = Buffer.concat(chunks).toString("utf8");
    const path = req.url.split("?")[0];
    if (path === "/v1/closed") return req.socket.destroy();
    let status = 200, text = "ok\n";
    const headers = { "Content-Type": "text/plain", Connection: "close" };
    res.sendDate = false;
    if (path === "/v1/echo") {
      text = [req.method, req.url, req.headers["x-demo"] || "-", body].join("|") + "\n";
    } else if (path === "/v1/form") {
      text = ["name=\"k\"", "value"].map(key => body.includes(key)).join(",") + "\n";
    } else if (path === "/v1/meta") {
      text = [req.headers["user-agent"], req.headers.referer, req.headers.cookie].join("|") + "\n";
    } else if (path === "/v1/error") {
      status = 404;
      text = "absent\n";
    } else if (path === "/v1/big") {
      text = "x".repeat(64);
    } else if (path === "/v1/slow") {
      await new Promise(resolve => setTimeout(resolve, 180));
    } else if (["/v1/next", "/v1/loop", "/v1/out"].includes(path)) {
      status = 302;
      headers.Location = { "/v1/next": "/v1/ok", "/v1/loop": "/v1/loop", "/v1/out": "/other" }[path];
      text = "";
    } else if (path === "/v1/cookie") {
      headers["Set-Cookie"] = "demo=green";
    } else if (path !== "/v1/ok") {
      status = 403;
      text = "outside\n";
    }
    headers["Content-Length"] = Buffer.byteLength(text);
    res.writeHead(status, headers);
    res.end(text);
  });
  server.listen(47301, "127.0.0.1");
  await once(server, "listening");
  return server;
}
