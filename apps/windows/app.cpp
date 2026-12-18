#include "client.hpp"
#include "ui.hpp"
#include <algorithm>
#include <cstdio>
#include <memory>

namespace pico {
constexpr LPCWSTR room_ids[]{L"lobby",L"game",L"work"};
const std::map<wstring,wstring> states{
    {L"offline",L"オフライン"},{L"ready",L"ルームを選んでください"},
    {L"connecting",L"接続中…"},{L"reconnecting",L"再接続中…"},
    {L"connected",L"通話中"},{L"loopback",L"マイクテスト中"}
};

wstring details(const wchar_t* label, HRESULT hr) {
    wchar_t code[32]{};
    swprintf_s(code,L"  (0x%08X)",unsigned(hr));
    return wstring(label)+code;
}

class App {
    Panel panel;
    Endpoint mic, speakers, game_audio;
    Video video;
    Source selected{};
    winrt::handle process;
    std::vector<Device> inputs, outputs;
    std::vector<std::pair<wstring,wstring>> rows;
    std::map<wstring,int> gains;
    JsonObject snapshot;
    wstring track, notice;
    ULONGLONG stats_tick{}, adapt_tick{}, retry_at{}, pending_share{}, save_after{};
    bool smoke{}, slow{true}, discard{}, stopping{}, leaving{}, announced{};

    bool flag(const wchar_t* key) const { return pico::flag(snapshot,key); }
    wstring state() const { return value(snapshot,L"state"); }
    void enable(int id, bool enabled) {
        if (bool(IsWindowEnabled(panel[id])) != enabled) EnableWindow(panel[id],enabled);
    }
    void refresh(Control control, std::vector<Device>& items) {
        auto prev = panel.selected(control);
        wstring old = prev >= 0 ? items.at(prev).id : L"";
        auto found = devices(control == Input);
        int index{};
        std::vector<wstring> names;
        for (const auto& device : found) {
            if (device.id == old) index = int(names.size());
            names.push_back(device.label);
        }
        if (!old.empty() && !index) {
            index = int(names.size());
            names.push_back(L"未接続のデバイス");
            found.push_back({names.back(),old});
        }
        items = std::move(found);
        panel.choices(control,names,index);
    }
    void reload() {
        try { refresh(Input,inputs); refresh(Output,outputs); }
        catch (...) { notice = L"音声デバイスを取得できません。一覧を更新してください"; }
    }
    void audio() {
        if (!flag(L"audio") || leaving) { mic.stop(); speakers.stop(); retry_at=0; return; }
        if (FAILED(mic.status.load()) || FAILED(speakers.status.load())) {
            auto hr = FAILED(mic.status.load()) ? mic.status.load() : speakers.status.load();
            notice = details(L"デバイスとマイクの許可を確認してください。再試行します",hr);
            mic.stop(); speakers.stop();
            retry_at = GetTickCount64()+3000;
        }
        if (GetTickCount64() < retry_at || inputs.empty() || outputs.empty()) return;
        if (flag(L"mute") || flag(L"deafen")) mic.stop();
        else if (!mic.thread.joinable()) mic.start(Sound::Mic,inputs.at(panel.selected(Input)).id);
        if (flag(L"deafen")) speakers.stop();
        else if (!speakers.thread.joinable())
            speakers.start(Sound::Speakers,outputs.at(panel.selected(Output)).id);
    }
    void release() {
        selected = {};
        process.close();
        if (panel.window && IsWindowVisible(panel.window)) {
            panel.label(Pick,L"対象を選ぶ");
            SendMessageW(panel[GameSound],BM_SETCHECK,BST_UNCHECKED,0);
        }
    }
    void stop_video(bool viewer) {
        stopping = true;
        pending_share = 0;
        game_audio.stop();
        video.stop();
        if (!viewer) release();
        send(viewer ? L"stop_watch" : L"stop_share");
    }
    bool valid_source(bool sound) const {
        if (selected.monitor) {
            MONITORINFO info{sizeof(info)};
            return !sound && GetMonitorInfoW(selected.monitor,&info);
        }
        DWORD current{};
        GetWindowThreadProcessId(selected.window,&current);
        return current && process && WaitForSingleObject(process.get(),0)==WAIT_TIMEOUT &&
               Consent{selected.pid,current,GetCurrentProcessId(),sound}.allowed();
    }
    void screen() {
        const bool watching = flag(L"watching"), sharing = flag(L"sharing");
        if (!watching && !sharing) stopping = false;
        if (sharing) pending_share = 0;
        if (!sharing && announced) release();
        announced = sharing;
        if (sharing && !stopping && !leaving && !valid_source(flag(L"game_audio"))) {
            notice = L"対象が終了しました。共有を停止しました";
            stop_video(false);
            return;
        }
        if (pending_share && GetTickCount64() > pending_share) {
            stop_video(false);
            notice = L"共有の開始がタイムアウトしました";
            return;
        }
        auto mode = watching ? Video::Watch : flag(L"capture") && sharing ? Video::Share : Video::Off;
        if (stopping || leaving) mode = Video::Off;
        if (video.active != mode) { video.stop(); game_audio.stop(); }
        if (mode == Video::Off) return;
        if (mode == Video::Share && GetTickCount64()>=adapt_tick) {
            adapt_tick = GetTickCount64()+1000;
            auto metrics = snapshot.GetNamedObject(L"stats");
            video.poor = adapt(video.poor.load(),metrics.GetNamedNumber(L"loss_pct",0),
                               metrics.GetNamedNumber(L"rtt_ms",0));
            if (video.poor.load()>=2) notice = L"回線に合わせて画面共有を 720p15 に抑えています";
        }
        bool sound = mode == Video::Share && flag(L"game_audio");
        if (FAILED(game_audio.status.load())) {
            notice = details(L"対象アプリの音声取得に失敗しました。音声を外してお試しください",
                             game_audio.status.load());
            stop_video(false);
        } else if (auto hr = video.status.load(); FAILED(hr)) {
            notice = hr == RO_E_CLOSED ? L"共有または視聴を終了しました" :
                details(L"映像の権限・GPU・H.264 対応を確認してください",hr);
            stop_video(watching);
        } else if (video.active == Video::Off) {
            video.start(mode,selected,unsigned(snapshot.GetNamedNumber(L"quality",720)));
            if (sound) game_audio.start(Sound::Game,L"",selected.pid);
        }
    }
    wstring member() {
        int selected_row = int(SendMessageW(panel[Members],LB_GETCURSEL,0,0));
        return selected_row >= 0 && size_t(selected_row)<rows.size() ? rows[selected_row].first : L"";
    }
    void level() {
        auto id = member();
        enable(Level,!id.empty() && id != value(snapshot,L"device_id"));
        SendMessageW(panel[Level],CB_SETCURSEL,gains.contains(id) ? gains.at(id) : 10,0);
    }
    void update_members(const JsonObject& room) {
        auto joined = value(room,L"room_id")==value(snapshot,L"room");
        auto members = room.GetNamedArray(L"members");
        for (int i=0; i<3; ++i) {
            if (value(room,L"room_id")!=room_ids[i]) continue;
            panel.label(Lobby+i, (joined ? L"●  " : L"") + value(room,L"name") +
                                 L"     " + std::to_wstring(members.Size()) + L" / 10");
        }
        if (!joined) return;
        wstring sharing;
        for (const auto& t : room.GetNamedArray(L"tracks")) {
            auto item = t.GetObject();
            if (value(item,L"kind")==L"screen") {
                track = value(item,L"id");
                sharing = value(item,L"owner_device_id");
            }
        }
        std::vector<std::pair<wstring,wstring>> names;
        for (const auto& entry : members) {
            auto m = entry.GetObject();
            auto id = value(m,L"device_id");
            wstring line = pico::flag(m,L"speaking") ? L" ●   " : L" ○   ";
            line += value(m,L"display_name");
            if (id==value(snapshot,L"device_id")) line+=L"  (自分)";
            if (id==sharing) line+=L"  共有中";
            if (pico::flag(m,L"deafen")) line+=L"  消音";
            else if (pico::flag(m,L"mute")) line+=L"  ミュート";
            names.emplace_back(id,line);
        }
        display(std::move(names));
    }
    void display(std::vector<std::pair<wstring,wstring>> names) {
        if (names == rows) return;
        auto chosen = member();
        auto list = panel[Members];
        SendMessageW(list,WM_SETREDRAW,FALSE,0);
        SendMessageW(list,LB_RESETCONTENT,0,0);
        rows = std::move(names);
        for (auto& [id,line] : rows) {
            auto i = SendMessageW(list,LB_ADDSTRING,0,reinterpret_cast<LPARAM>(line.c_str()));
            if (id==chosen) SendMessageW(list,LB_SETCURSEL,i,0);
        }
        SendMessageW(list,WM_SETREDRAW,TRUE,0);
        InvalidateRect(list,nullptr,TRUE);
        level();
    }
    void stats() {
        if (GetTickCount64() < stats_tick) return;
        stats_tick = GetTickCount64()+1000;
        auto metrics = snapshot.GetNamedObject(L"stats");
        auto number = [&](LPCWSTR key){ return metrics.GetNamedNumber(key,0); };
        wchar_t info[180]{};
        swprintf_s(info,L"RTT %.0f ms     揺らぎ %.0f ms     損失 %.2f%%     送信 %.1f KiB     受信 %.1f KiB",
            number(L"rtt_ms"),number(L"jitter_ms"),number(L"loss_pct"),
            number(L"sent")/1024,number(L"received")/1024);
        panel.label(Traffic,info);
    }
    void draw() {
        track.clear();
        auto current = state();
        auto connected = current==L"connected", offline = current==L"offline";
        auto muted = flag(L"mute"), deaf = flag(L"deafen");
        auto sharing = flag(L"sharing"), watching = flag(L"watching");
        auto ready = connected || current==L"ready";
        auto loop = current==L"loopback";
        for (auto r : snapshot.GetNamedArray(L"rooms")) update_members(r.GetObject());
        if (value(snapshot,L"room").empty()) display({});
        panel.label(Status, states.contains(current) ? states.at(current) : L"切断中");
        panel.label(Mute, muted ? L"マイクを有効にする" : L"マイクをミュート");
        panel.label(Deafen, deaf ? L"入出力を復帰" : L"入出力をミュート");
        panel.label(VoiceTest,loop ? L"テスト終了" : L"マイクテスト");
        panel.label(Share, sharing || pending_share ? L"共有を停止" : L"共有を開始");
        panel.label(Watch, watching ? L"視聴終了" : L"視聴");
        if (!selected.window && !selected.monitor) panel.label(Pick,L"対象を選ぶ");
        for (auto id : {EndpointUrl,Name,Invite,Register}) enable(id,offline);
        for (auto id : {Lobby,Game,Work}) enable(id,ready);
        for (auto id : {Pick,Quality,GameSound}) enable(id,connected && !sharing && !watching && !pending_share);
        enable(VoiceTest,offline || loop);
        enable(Leave,flag(L"audio") || current==L"reconnecting" || current==L"connecting");
        enable(Share,sharing || pending_share || (connected && !watching && track.empty()));
        enable(Watch,watching || (connected && !sharing && !track.empty()));
        enable(Mute,!deaf);
        enable(GameLevel,watching);
        auto error = value(snapshot,L"error");
        panel.label(Notice,!notice.empty() ? notice : !error.empty() ? error :
            sharing && !flag(L"capture") ? L"視聴者を待っています。映像とゲーム音声の取得は停止中です" :
            L"ヘッドセット推奨   ・   閉じると通知領域で通話を継続します");
        stats();
    }
    void choose() {
        std::vector<wstring> titles;
        auto list = sources(titles);
        HMENU menu = CreatePopupMenu();
        for (size_t i=0; i<titles.size(); ++i) AppendMenuW(menu,MF_STRING,i+1,titles[i].c_str());
        RECT rect{};
        GetWindowRect(panel[Pick],&rect);
        auto item = TrackPopupMenu(menu,TPM_RETURNCMD|TPM_NONOTIFY,rect.left,rect.bottom,0,panel.window,nullptr);
        DestroyMenu(menu);
        if (item <= 0 || size_t(item)>list.size()) return;
        release();
        selected = list.at(item-1);
        if (selected.pid) process = winrt::handle{OpenProcess(SYNCHRONIZE,FALSE,selected.pid)};
        if (!valid_source(false)) {
            release();
            notice = L"対象を開けません。別のウィンドウを選択してください";
            return;
        }
        panel.label(Pick,titles.at(item-1));
    }
    void share() {
        if (flag(L"sharing") || pending_share) { stop_video(false); return; }
        auto sound = panel.checked(GameSound);
        if (!valid_source(sound)) {
            notice = L"対象を選択してください。音声付きの共有にはアプリのウィンドウが必要です";
            return;
        }
        auto msg = action(L"share");
        msg.SetNamedValue(L"quality",JsonValue::CreateNumberValue(panel.selected(Quality) ? 1080 : 720));
        msg.SetNamedValue(L"audio",JsonValue::CreateBooleanValue(sound));
        send(msg);
        pending_share = GetTickCount64()+15000;
    }
    void login() {
        auto msg = action(L"login");
        msg.SetNamedValue(L"endpoint",JsonValue::CreateStringValue(panel.read(EndpointUrl)));
        msg.SetNamedValue(L"name",JsonValue::CreateStringValue(panel.read(Name)));
        msg.SetNamedValue(L"invite",JsonValue::CreateStringValue(panel.read(Invite)));
        SetWindowTextW(panel[Invite],L"");
        send(msg);
        discard = false;
    }
    void adjust(Control id) {
        if (id==Input || id==Output) {
            if (id==Input) mic.stop(); else speakers.stop();
            retry_at=0;
            return;
        }
        if (id!=Level && id!=GameLevel) return;
        wstring key = id==Level ? member() : L"screen_audio";
        auto index = panel.selected(id);
        auto msg = action(L"volume");
        msg.SetNamedValue(L"device",JsonValue::CreateStringValue(key));
        msg.SetNamedValue(L"gain",JsonValue::CreateNumberValue(index/10.));
        send(msg);
        gains[key] = index;
    }
    void leave(bool logout) {
        leaving = true;
        pending_share=0;
        video.stop(); game_audio.stop(); release();
        mic.stop(); speakers.stop();
        send(logout ? L"logout" : L"leave");
        if (logout) {
            gains.clear();
            discard=true;
            Login::forget();
        }
    }
public:
    void initialize(HWND hwnd, bool test) {
        smoke=test;
        panel.form(hwnd,test);
        enable(Level,false);
        if (!smoke) {
            reload();
            try { SetWindowTextW(panel[EndpointUrl],Login::resume().c_str()); }
            catch (...) { notice=L"資格情報を読み込めません。設定を確認してください"; }
        }
        SetTimer(hwnd,1,1000,nullptr);
        poll();
    }
    void poll() {
        if (!smoke && GetTickCount64()>=save_after) {
            save_after=GetTickCount64()+1000;
            try { Login::persist(discard); }
            catch (...) { notice=L"登録情報を資格情報マネージャーに保存できません"; }
        }
        std::array<char,65536> json{};
        if (!pico_snapshot(json.data(),json.size())) return;
        snapshot = JsonObject::Parse(winrt::to_hstring(std::string_view(json.data())));
        if (!flag(L"audio") && !flag(L"sharing") && !flag(L"watching")) leaving=false;
        bool idle = !flag(L"audio") && !pending_share && state()!=L"connecting";
        if (idle != slow) { slow=idle; SetTimer(panel.window,1,idle ? 1000 : 150,nullptr); }
        audio();
        screen();
        if (IsWindowVisible(panel.window) && !IsIconic(panel.window)) draw();
    }
    void command(Control id, WORD event) {
        notice.clear();
        if (event==CBN_SELCHANGE && id!=Members) return adjust(id);
        if (id==Members && event==LBN_SELCHANGE) return level();
        if (event!=BN_CLICKED) return;
        switch (id) {
        case Quit: DestroyWindow(panel.window); break;
        case Register: login(); break;
        case Logout: leave(true); break;
        case Lobby: case Game: case Work: {
            auto msg = action(L"join");
            msg.SetNamedValue(L"room",JsonValue::CreateStringValue(room_ids[id-Lobby]));
            if (value(snapshot,L"room")!=room_ids[id-Lobby]) {
                if (flag(L"watching") || flag(L"sharing") || pending_share) stop_video(flag(L"watching"));
                release();
                send(msg);
            }
            break;
        }
        case VoiceTest: if (state()==L"loopback") leave(false); else send(L"loopback"); break;
        case Leave: leave(false); break;
        case Mute: case Deafen: {
            auto op = id==Mute ? L"mute" : L"deafen";
            auto msg = action(op);
            msg.SetNamedValue(L"value",JsonValue::CreateBooleanValue(!flag(op)));
            send(msg);
            break;
        }
        case Pick: choose(); break;
        case Share: share(); break;
        case Watch:
            if (flag(L"watching")) stop_video(true);
            else {
                auto msg=action(L"watch");
                msg.SetNamedValue(L"track",JsonValue::CreateStringValue(track));
                send(msg);
            }
            break;
        case Reload: reload(); break;
        case Export: export_stats(panel.window,snapshot); break;
        default: return;
        }
        if (id!=Quit) SetTimer(panel.window,2,100,nullptr);
    }
    bool discarded() const { return discard; }
    bool media_idle() const {
        return !video.thread.joinable() && !game_audio.thread.joinable() &&
               !mic.thread.joinable() && !speakers.thread.joinable() && !flag(L"audio");
    }
    void fault() { notice=L"操作に失敗しました。接続先、入力内容、権限を確認してください"; }
    Panel& ui() { return panel; }
};

std::unique_ptr<App> app;
bool smoke{};
bool checked{};
LRESULT CALLBACK procedure(HWND hwnd, UINT message, WPARAM w, LPARAM l) {
    static UINT taskbar = RegisterWindowMessageW(L"TaskbarCreated");
    try {
        auto& panel = app->ui();
        if (message==taskbar) panel.setup_tray(smoke);
        switch (message) {
        case WM_CREATE: app->initialize(hwnd,smoke); return 0;
        case WM_COMMAND: app->command(Control(LOWORD(w)),HIWORD(w)); return 0;
        case WM_TIMER: if (w==2) KillTimer(hwnd,2); app->poll(); return 0;
        case WM_CTLCOLORSTATIC: {
            auto dc = reinterpret_cast<HDC>(w);
            int id = GetDlgCtrlID(reinterpret_cast<HWND>(l));
            SetBkMode(dc,TRANSPARENT);
            SetTextColor(dc,id==Status || id==Title ? RGB(0,102,105) : RGB(32,51,72));
            return reinterpret_cast<LRESULT>(panel.bg);
        }
        case WM_CLOSE:
            ShowWindow(hwnd,panel.has_tray || smoke ? SW_HIDE : SW_MINIMIZE);
            return 0;
        case tray_message:
            if (l==WM_RBUTTONUP) {
                POINT pt{}; GetCursorPos(&pt);
                auto menu=CreatePopupMenu();
                AppendMenuW(menu,MF_STRING,1,L"Pico Voice を開く");
                AppendMenuW(menu,MF_STRING,2,L"終了");
                SetForegroundWindow(hwnd);
                auto id=TrackPopupMenu(menu,TPM_RETURNCMD,pt.x,pt.y,0,hwnd,nullptr);
                DestroyMenu(menu);
                if (id==2) { DestroyWindow(hwnd); return 0; }
                if (id!=1) return 0;
            } else if (l!=WM_LBUTTONUP) return 0;
            ShowWindow(hwnd,SW_RESTORE); SetForegroundWindow(hwnd); app->poll();
            return 0;
        case WM_DESTROY: PostQuitMessage(0); return 0;
        }
    } catch (...) {
        if (message==WM_CREATE) return -1;
        app->fault();
        return 0;
    }
    return DefWindowProcW(hwnd,message,w,l);
}

int run(HINSTANCE instance) {
    app = std::make_unique<App>();
    auto& panel = app->ui();
    WNDCLASSW cls{};
    cls.hInstance=instance;
    cls.hCursor=LoadCursorW(nullptr,IDC_ARROW);
    cls.hIcon=LoadIconW(nullptr,IDI_APPLICATION);
    cls.hbrBackground=panel.bg;
    cls.lpfnWndProc=procedure;
    cls.lpszClassName=L"PicoVoice";
    winrt::check_bool(RegisterClassW(&cls));
    DWORD style=WS_CAPTION|WS_SYSMENU|WS_MINIMIZEBOX|WS_CLIPCHILDREN;
    RECT rect{0,0,panel.scaled(740),panel.scaled(596)};
    AdjustWindowRect(&rect,style,FALSE);
    auto hwnd=CreateWindowW(cls.lpszClassName,L"Pico Voice",style,CW_USEDEFAULT,CW_USEDEFAULT,
        rect.right-rect.left,rect.bottom-rect.top,nullptr,nullptr,instance,nullptr);
    if (!hwnd) winrt::throw_last_error();
    ShowWindow(hwnd,SW_SHOWNORMAL);
    app->poll();
    if (smoke) {
        SendMessageW(hwnd,WM_CLOSE,0,0);
        bool hidden = !IsWindowVisible(hwnd);
        SendMessageW(hwnd,tray_message,0,WM_LBUTTONUP);
        checked = hidden && IsWindowVisible(hwnd) && IsWindow(panel[Register]) &&
                  !IsWindowEnabled(panel[Share]) && app->media_idle();
        PostMessageW(hwnd,WM_COMMAND,Quit,0);
    }
    MSG msg{};
    while (GetMessageW(&msg,nullptr,0,0)>0) {
        if (!IsDialogMessageW(hwnd,&msg)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    return smoke && !checked ? 2 : 0;
}
}

int WINAPI wWinMain(HINSTANCE instance,HINSTANCE,LPWSTR args,int) {
    using namespace pico;
    SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32|LOAD_LIBRARY_SEARCH_APPLICATION_DIR);
    SetProcessDPIAware();
    winrt::init_apartment(winrt::apartment_type::single_threaded);
    INITCOMMONCONTROLSEX init{sizeof(init),ICC_STANDARD_CLASSES};
    InitCommonControlsEx(&init);
    smoke = args && wcscmp(args,L"--smoke")==0;
    pico_init();
    int result=1;
    try { result=run(instance); }
    catch (...) {
        if (!smoke) MessageBoxW(nullptr,L"起動できませんでした",L"Pico Voice",MB_ICONERROR);
    }
    bool discard = app && app->discarded();
    app.reset();
    pico_shutdown();
    if (!smoke) {
        try { Login::persist(discard); }
        catch (...) { result = 1; OutputDebugStringW(L"Pico Voice: credential update failed"); }
    }
    winrt::uninit_apartment();
    return result;
}
