export const TOKEN = /^[0-9a-f]{64}$/;
export const ROOMS = { lobby: "雑談", game: "ゲーム", work: "作業" };
export function originOf(value) {
  let url;
  try { url = new URL(value); } catch { throw new Error("PICO_WORKER_ORIGIN に Worker の HTTPS URL が必要です。"); }
  if (url.protocol !== "https:" || url.username || url.password || url.pathname !== "/" ||
      url.search || url.hash || !/^[a-z0-9.-]+(?::[0-9]+)?$/i.test(url.host))
    throw new Error("PICO_WORKER_ORIGIN は HTTPS のオリジンのみ指定してください。");
  return url.origin;
}
export const wsTarget = (origin, token) => {
  if (!TOKEN.test(token)) throw new Error("端末の認証が無効です。");
  return [originOf(origin).replace(/^https:/, "wss:") + "/v1/ws", ["pico.v1", "auth." + token]];
};
export function requestPayload(body, id = crypto.randomUUID()) {
  return JSON.stringify({ ...body, request_id: id });
}
export function rtcEvent(type, room_id, payload = {}, request_id = crypto.randomUUID()) {
  return { v: 1, type, room_id, payload, request_id };
}
export function remoteMics(snapshot, room, ownDevice) {
  const list = snapshot?.rooms?.find((item) => item.room_id === room)?.tracks ?? [];
  return list.filter((item) => item.kind === "mic" && !item.waiting && item.owner_device_id !== ownDevice);
}
export function iceConfig(iceServers) {
  if (!Array.isArray(iceServers)) throw new Error("TURN設定を取得できません。");
  // Browser engines can reject an entire config for the legacy port-53 URL.
  const servers = iceServers.flatMap((s) => {
    const urls = (Array.isArray(s.urls) ? s.urls : [s.urls]).filter(
      (u) => typeof u === "string" && /^(stun|turns?):/i.test(u) && !/:53(?:\?|$)/.test(u)
    );
    return urls.length ? [{ urls, ...(s.username ? { username: s.username, credential: s.credential } : {}) }] : [];
  });
  if (!servers.length) throw new Error("利用できるTURN/STUNサーバーがありません。");
  return { iceServers: servers, bundlePolicy: "max-bundle" };
}
export function shortError(err) {
  const translations = {
    INVALID_INVITE: "招待コードが無効か、すでに使われています。",
    AUTH_REQUIRED: "ログインの有効期限が切れました。",
    INVALID_REFRESH: "この端末の登録は期限切れです。新しい招待コードが必要です。",
    ROOM_FULL: "この部屋は満員です。",
    RATE_LIMIT: "操作が多すぎます。少し待ってからやり直してください。",
    BUDGET_EXHAUSTED: "通話の利用上限に達しました。",
    REALTIME_UNAVAILABLE: "音声サーバーに接続できません。少し待ってからお試しください。",
    WEB_ORIGIN_FORBIDDEN: "Worker にこの Web サイトの URL が許可されていません。",
    NotAllowedError: "ブラウザのマイク権限を許可してください。",
    NotFoundError: "マイクが見つかりません。",
    NotReadableError: "マイクを読み込めません。ほかのアプリが使っていないか確認してください。",
    OperationError: "音声接続のセットアップに失敗しました。入り直してください。",
    AbortError: "接続が中断されました。もう一度お試しください。",
    TimeoutError: "サーバーからの応答がありません。通信状況をご確認ください。"
  };
  if (err instanceof TypeError) return "接続できません。通信状況と Worker の WEB_ORIGIN を確認してください。";
  return translations[err?.code] ?? translations[err?.name] ?? err?.message ?? "接続できませんでした。";
}
