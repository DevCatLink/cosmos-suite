// The list of all apps and their program sizes. The rest of the page works without this file.
{
  const apps = [
    ["files", "Files", "Tabs, two panes, search, archives"],
    ["gallery", "Gallery", "All photos and videos on the PC"],
    ["photo", "Photo", "Photo editor with RAW support"],
    ["video", "Studio", "Video editor"],
    ["motion", "Motion", "Motion graphics and titles"],
    ["record", "Record", "Screen recording and streaming"],
    ["music", "Music", "Player for Spotify Premium, unofficial"],
    ["play", "Play", "Streams games from your gaming PC"],
    ["chat", "AI", "claude.ai in tabs, unofficial, and a writing helper on the PC"],
    ["write", "Write", "Spelling and grammar while you type"],
    ["select", "Select", "Circle anything on screen to search it"],
    ["index", "Index", "Finds photos by what is in them"],
    ["mail", "Mail", "Email for all your accounts"],
    ["messenger", "Messenger", "WhatsApp Web in its own window, unofficial"],
    ["lounge", "Lounge", "Discord in its own window, unofficial"],
    ["share", "Share", "Quick Share with your phone"],
    ["display", "Display", "An Android tablet as a second screen"],
    ["taskbar", "Taskbar", "Taskbar, Control Center, launcher"],
    ["desktop", "Desktop", "Widgets and wallpaper"],
    ["settings", "Settings", "Windows and Cosmos settings together"],
    ["tasks", "Tasks", "Task manager"],
    ["move", "Move", "Moves everything to a new laptop"],
    ["update", "Update", "Keeps the apps up to date"],
  ];
  document.getElementById("grid").innerHTML = apps.map(([i, n, t]) =>
    `<li><img src="icons/${i}.png" width="56" height="56" alt="" loading="lazy"><div><b>${n}</b><span>${t}</span></div></li>`).join("");
  const sizes = [["Tasks", 6.1, "#1fb196"], ["Gallery", 6.3, "#f55d70"], ["Photo", 7.8, "#ff7a45"], ["Studio", 8.7, "#8f6bff"], ["Files", 9.2, "#ffb33e"], ["Mail", 10.3, "#ff5a4f"]];
  document.getElementById("sizes").innerHTML = sizes.map(([n, s, c]) =>
    `<li><span>${n}</span><i style="width:${s / 10.3 * 100}%;background:${c}"></i><b>${s.toFixed(1)} MB</b></li>`).join("");
}
