import http from "node:http";
const req = http.get(
  {
    host: "127.0.0.1",
    port: process.env.PORT || 8790,
    path: "/healthz",
    headers: { Host: new URL(process.env.QA_ORIGIN).host },
    timeout: 3200,
  },
  (res) => {
    res.resume();
    process.exitCode = res.statusCode === 200 ? 0 : 1;
  },
);
req.on("error", () => {
  process.exitCode = 1;
});
req.on("timeout", () => req.destroy());
