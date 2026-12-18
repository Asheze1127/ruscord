One process, one engine. Call pico_init once. Commands via pico_command, snapshot via pico_snapshot.
JSON commands (one object), string ids. endpoint is HTTPS origin (no path); store last origin separately and scope refresh to EXACT origin. poll pico_take_refresh every second even hidden and store if nonempty. Never log secrets.

    {"op":"login","endpoint":"https://example.com","invite":"...","name":"..."}
    {"op":"resume","endpoint":"https://example.com","refresh":"..."}
    {"op":"join","room":"lobby"}  // lobby/game/work. Also for moving
    {"op":"leave"}
    {"op":"loopback"} // offline mic test, leave to stop; headset
    {"op":"mute","value":true}
    {"op":"deafen","value":true}
    {"op":"volume","device":"...","gain":1.0} // 0..2 use device "screen_audio" for shared audio
    {"op":"share","quality":720,"audio":false} // 720|1080 after picking source
    {"op":"stop_share"}
    {"op":"watch","track":"..."} // screen track id only, includes associated audio if any
    {"op":"stop_watch"}
    {"op":"logout"}

Snapshot ALWAYS contains these fields, empty strings/arrays if absent. Update UI only when visible. poll 5-10Hz for media lifecycle, 1Hz when idle. Give user local errors for IO/permission failures, recover devices. Explicit leave/stop on failure. No device capture before audio=true. No screen capture or encoder until capture=true. Stop and release if false. Release source if sharing=false (except while waiting for command). keyframes every ~1s. Viewer only while watching=true. Mute is manual, deafen additionally mutes mic. Stats update no faster than 1Hz; offer local stats JSON export. State values offline, connecting, ready, connected, reconnecting, loopback.
    
    {"state":"ready","error":"","device_id":"","room":"","mute":false,"deafen":false,"audio":false,"sharing":false,"capture":false,"watching":false,"quality":720,"game_audio":false,"rooms":[{"room_id":"lobby","name":"雑談","members":[{"member_id":"","device_id":"","display_name":"","mute":false,"deafen":false,"speaking":false}],"tracks":[{"id":"","kind":"screen","owner_device_id":"","viewers":0}]}],"stats":{"rtt_ms":0,"jitter_ms":0,"loss_pct":0.0,"sent":0,"received":0}}
