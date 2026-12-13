// The only bridge between the page and the shell: a call by channel name, and a listener by channel name. What a channel may do is
// decided in main.mjs (the handlers that exist); the page cannot reach Node or Electron any other way (context isolation, sandbox).
const { contextBridge, ipcRenderer } = require('electron')

contextBridge.exposeInMainWorld('seshatElectron', {
  invoke: (channel, payload) => ipcRenderer.invoke(`seshat:${channel}`, payload),
  on: (channel, listener) => {
    const handler = (_event, payload) => listener(payload)
    ipcRenderer.on(`seshat:${channel}`, handler)
    return () => ipcRenderer.removeListener(`seshat:${channel}`, handler)
  }
})
