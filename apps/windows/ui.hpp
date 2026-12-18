#pragma once
#include "platform.hpp"
#include <shellapi.h>
#include <commctrl.h>
#include <map>

namespace pico {
enum Control {
    Title=100, Status, Quit, Account, EndpointUrl, Name, Invite, Register, Logout,
    VoiceTest, Rooms, Lobby, Game, Work, Leave, Members, Volume, Level, Mute, Deafen,
    Devices, Reload, Input, Output, Sharing, Quality, GameSound, Pick, Share, Watch,
    GameLevel, Traffic, Export, Notice
};
constexpr UINT tray_message = WM_APP + 1;
struct Panel {
    HWND window{};
    HFONT body{}, title{}, caption_font{}, heading{};
    HBRUSH bg = CreateSolidBrush(RGB(246,248,251));
    NOTIFYICONDATAW tray{};
    bool has_tray{};
    std::map<int,HWND> controls;
    std::map<int,wstring> labels;
    int scaled(int size) const { return MulDiv(size, int(GetDpiForSystem()), 96); }
    HWND operator[](int id) { return controls.at(id); }
    void label(int id, const wstring& text) {
        if (labels[id] == text) return;
        SetWindowTextW((*this)[id],text.c_str());
        labels[id] = text;
    }
    wstring read(int id) {
        auto hwnd = (*this)[id];
        wstring result(GetWindowTextLengthW(hwnd)+1,0);
        auto n = GetWindowTextW(hwnd,result.data(),int(result.size()));
        result.resize(n);
        return result;
    }
    HWND add(Control id, LPCWSTR cls, LPCWSTR text, DWORD style,
             int x, int y, int w, int h, HFONT font = nullptr) {
        HWND hwnd = CreateWindowExW(0,cls,text,WS_VISIBLE|WS_CHILD|style,scaled(x),scaled(y),
            scaled(w),scaled(h),window,reinterpret_cast<HMENU>(INT_PTR(id)),GetModuleHandleW(nullptr),nullptr);
        if (!hwnd) winrt::throw_last_error();
        SendMessageW(hwnd,WM_SETFONT,reinterpret_cast<WPARAM>(font ? font : body),FALSE);
        controls[id] = hwnd;
        labels[id] = text;
        return hwnd;
    }
    void button(Control id, LPCWSTR text, int x, int y, int width) {
        add(id,L"BUTTON",text,WS_TABSTOP,x,y,width,31);
    }
    void text(Control id, LPCWSTR caption, int x, int y, int w, HFONT font) {
        add(id,L"STATIC",caption,SS_NOPREFIX|SS_ENDELLIPSIS|SS_CENTERIMAGE,x,y,w,28,font);
    }
    void edit(Control id, LPCWSTR hint, int x, int width, int limit) {
        HWND field = add(id,L"EDIT",L"",WS_BORDER|WS_TABSTOP|ES_AUTOHSCROLL|
            (id == Invite ? ES_PASSWORD : 0),24+x,97,width,27);
        SendMessageW(field,EM_SETCUEBANNER,TRUE,reinterpret_cast<LPARAM>(hint));
        SendMessageW(field,EM_SETLIMITTEXT,limit,0);
    }
    void combo(Control id, int x, int y, int width) {
        add(id,L"COMBOBOX",L"",WS_TABSTOP|CBS_DROPDOWNLIST|WS_VSCROLL,x,y,width,280);
    }
    void choices(Control id, const std::vector<wstring>& items, int index=0) {
        auto c = (*this)[id];
        SendMessageW(c,CB_RESETCONTENT,0,0);
        for (const auto& item : items)
            SendMessageW(c,CB_ADDSTRING,0,reinterpret_cast<LPARAM>(item.c_str()));
        SendMessageW(c,CB_SETCURSEL,index,0);
    }
    int selected(Control id) { return int(SendMessageW((*this)[id],CB_GETCURSEL,0,0)); }
    bool checked(Control id) { return SendMessageW((*this)[id],BM_GETCHECK,0,0) == BST_CHECKED; }
    HFONT font(int height, int weight) {
        return CreateFontW(-scaled(height),0,0,0,weight,FALSE,FALSE,FALSE,DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,CLIP_DEFAULT_PRECIS,CLEARTYPE_QUALITY,DEFAULT_PITCH,L"Yu Gothic UI");
    }
    void form(HWND parent, bool test) {
        window = parent;
        body = font(15,FW_NORMAL);
        caption_font = font(13,FW_NORMAL);
        title = font(26,FW_BOLD);
        heading = font(16,FW_BOLD);
        text(Title,L"Pico Voice",24,18,152,title);
        text(Status,L"起動中",188,20,292,heading);
        button(VoiceTest,L"マイクテスト",508,17,120);
        button(Quit,L"終了",638,17,78);
        text(Account,L"デバイス登録   /   招待を受け取ったサーバーを指定",24,62,536,heading);
        button(Logout,L"登録を解除",598,59,118);
        edit(EndpointUrl,L"https://サーバー",0,250,512);
        edit(Name,L"表示名",260,136,64);
        edit(Invite,L"招待コード",406,158,512);
        button(Register,L"登録して接続",598,95,118);
        rooms();
        settings();
        setup_tray(test);
    }
    void rooms() {
        text(Rooms,L"ボイスルーム",24,144,172,heading);
        button(Lobby,L"雑談",24,180,162);
        button(Game,L"ゲーム",24,218,162);
        button(Work,L"作業",24,256,162);
        button(Leave,L"退出",24,294,162);
        add(Members,L"LISTBOX",L"",WS_TABSTOP|WS_BORDER|WS_VSCROLL|LBS_NOTIFY|LBS_NOINTEGRALHEIGHT,
            206,150,302,175);
        text(Volume,L"選択中のメンバー音量",526,144,195,caption_font);
        combo(Level,526,177,190);
        button(Mute,L"マイクをミュート",526,238,190);
        button(Deafen,L"入出力をミュート",526,278,190);
    }
    void settings() {
        text(Devices,L"音声デバイス   /   入力 ・ 出力",24,342,438,heading);
        button(Reload,L"一覧を更新",598,339,118);
        combo(Input,24,379,336);
        combo(Output,370,379,346);
        text(Sharing,L"画面共有",24,420,136,heading);
        combo(Quality,162,420,117);
        choices(Quality,{L"720p30",L"1080p30"});
        add(GameSound,L"BUTTON",L"選択アプリと子プロセスの音声を含める",BS_AUTOCHECKBOX|WS_TABSTOP,
            292,417,424,30);
        button(Pick,L"対象を選ぶ",24,457,236);
        button(Share,L"共有を開始",270,457,128);
        button(Watch,L"視聴",408,457,112);
        combo(GameLevel,530,459,186);
        std::vector<wstring> levels, game;
        for (int i=0; i<=200; i+=10) {
            auto percentage = std::to_wstring(i)+L"%";
            levels.push_back(percentage);
            game.push_back(L"共有音声   "+percentage);
        }
        choices(Level,levels,10);
        choices(GameLevel,game,10);
        text(Traffic,L"通信統計",24,510,570,caption_font);
        button(Export,L"統計を保存",598,507,118);
        text(Notice,L"ヘッドセットの使用を推奨します",24,548,692,caption_font);
    }
    void setup_tray(bool test) {
        tray.cbSize = sizeof(tray);
        tray.hWnd = window;
        tray.uID = 1;
        tray.uFlags = NIF_ICON|NIF_MESSAGE|NIF_TIP;
        tray.uCallbackMessage = tray_message;
        tray.hIcon = LoadIconW(nullptr,IDI_APPLICATION);
        wcscpy_s(tray.szTip,L"Pico Voice　開く / 終了");
        has_tray = !test && Shell_NotifyIconW(NIM_ADD,&tray);
    }
    ~Panel() {
        if (has_tray) Shell_NotifyIconW(NIM_DELETE,&tray);
        for (auto font : {body,title,caption_font,heading}) DeleteObject(font);
        DeleteObject(bg);
    }
};
}
