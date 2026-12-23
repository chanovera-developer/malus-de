// Malus DE Graft — Puente ligero para pestañas normales (ADR 0018, Fase 3).
// Nunca publica pestañas de navegación privada/incógnito ni esquemas distintos de http/https.

const api = typeof browser !== "undefined" ? browser : chrome;
const NATIVE_HOST = "dev.malus.graft";
const APP_ID = typeof browser !== "undefined" ? "firefox" : "chromium";

let lastPublishedUrl = "";

function isAllowedUrl(raw) {
  if (!raw || typeof raw !== "string") return false;
  try {
    const u = new URL(raw);
    return u.protocol === "http:" || u.protocol === "https:";
  } catch (_) {
    return false;
  }
}

function sendNative(msg) {
  try {
    const res = api.runtime.sendNativeMessage(NATIVE_HOST, msg);
    if (res && typeof res.catch === "function") {
      res.catch(() => {});
    }
  } catch (_) {
    // Host no instalado o malus-de-link inactivo: ignorar silenciosamente.
  }
}

function publishTab(tab) {
  if (!tab || tab.incognito || !isAllowedUrl(tab.url)) {
    if (lastPublishedUrl !== "") {
      lastPublishedUrl = "";
      sendNative({ action: "clear", app_id: APP_ID });
    }
    return;
  }
  if (tab.url === lastPublishedUrl) {
    return;
  }
  lastPublishedUrl = tab.url;
  sendNative({
    action: "publish",
    app_id: APP_ID,
    url: tab.url,
    title: (tab.title || tab.url).slice(0, 180),
  });
}

function refreshActiveTab() {
  api.tabs.query({ active: true, lastFocusedWindow: true }, (tabs) => {
    publishTab(tabs && tabs[0]);
  });
}

api.tabs.onActivated.addListener(() => refreshActiveTab());
api.tabs.onUpdated.addListener((_tabId, changeInfo, tab) => {
  if (tab.active && (changeInfo.url || changeInfo.title || changeInfo.status === "complete")) {
    publishTab(tab);
  }
});
api.windows.onFocusChanged.addListener((winId) => {
  if (winId === api.windows.WINDOW_ID_NONE) {
    return;
  }
  refreshActiveTab();
});
