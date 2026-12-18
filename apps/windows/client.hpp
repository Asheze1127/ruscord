#pragma once
#include "platform.hpp"
#include <cstring>
#undef GetObject
#include <wincred.h>
#include <commdlg.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.Data.Json.h>
#include <array>

namespace pico {
using namespace winrt::Windows::Data::Json;
inline wstring value(const JsonObject& data, const wchar_t* key) {
    return data.GetNamedString(key,L"").c_str();
}
inline bool flag(const JsonObject& data, const wchar_t* key) {
    return data.GetNamedBoolean(key,false);
}
inline JsonObject action(const wchar_t* op) {
    JsonObject message;
    message.SetNamedValue(L"op",JsonValue::CreateStringValue(op));
    return message;
}
inline void send(const JsonObject& message) {
    auto bytes = winrt::to_string(message.Stringify());
    auto ok = pico_command(bytes.c_str());
    SecureZeroMemory(bytes.data(),bytes.size());
    if (!ok) throw_hresult(E_INVALIDARG);
}
inline void send(const wchar_t* op) { send(action(op)); }

struct Login {
    static constexpr wchar_t target[] = L"PicoVoice/Device/v1";
    struct Secret {
        std::array<char,4096> bytes{};
        ~Secret() { SecureZeroMemory(bytes.data(),bytes.size()); }
    };
    static void persist(bool discard = false) {
        Secret secret;
        auto length = pico_take_refresh(secret.bytes.data(), secret.bytes.size());
        if (discard || !length) return;
        if (length > CRED_MAX_CREDENTIAL_BLOB_SIZE) throw_hresult(E_BOUNDS);
        // The authenticated endpoint and token are one indivisible credential.
        CREDENTIALW c{};
        c.Type = CRED_TYPE_GENERIC;
        c.TargetName = const_cast<wchar_t*>(target);
        c.CredentialBlob = reinterpret_cast<BYTE*>(secret.bytes.data());
        c.CredentialBlobSize = DWORD(length);
        c.Persist = CRED_PERSIST_LOCAL_MACHINE;
        winrt::check_bool(CredWriteW(&c,0));
    }
    static void forget() {
        if (!CredDeleteW(target,CRED_TYPE_GENERIC,0) && GetLastError() != ERROR_NOT_FOUND)
            winrt::throw_last_error();
    }
    static wstring resume() {
        PCREDENTIALW saved{};
        if (!CredReadW(target,CRED_TYPE_GENERIC,0,&saved)) {
            if (GetLastError() == ERROR_NOT_FOUND) return {};
            winrt::throw_last_error();
        }
        Secret secret;
        auto len = saved->CredentialBlobSize;
        if (len < secret.bytes.size()) std::memcpy(secret.bytes.data(),saved->CredentialBlob,len);
        SecureZeroMemory(saved->CredentialBlob,len);
        CredFree(saved);
        auto record = JsonObject::Parse(winrt::to_hstring(std::string_view(secret.bytes.data())));
        auto msg = action(L"resume");
        msg.SetNamedValue(L"endpoint",record.GetNamedValue(L"endpoint"));
        msg.SetNamedValue(L"refresh",record.GetNamedValue(L"refresh"));
        send(msg);
        return value(record,L"endpoint");
    }
};

inline void export_stats(HWND parent, const JsonObject& snapshot) {
    wchar_t file[MAX_PATH] = L"pico-stats.json";
    OPENFILENAMEW save{};
    save.lStructSize = sizeof(save);
    save.hwndOwner = parent;
    save.lpstrFilter = L"JSON\0*.json\0";
    save.lpstrFile = file;
    save.nMaxFile = MAX_PATH;
    save.lpstrDefExt = L"json";
    save.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    if (!GetSaveFileNameW(&save)) return;
    auto bytes = winrt::to_string(snapshot.GetNamedObject(L"stats").Stringify());
    winrt::file_handle handle{CreateFileW(file,GENERIC_WRITE,0,nullptr,CREATE_ALWAYS,
                                          FILE_ATTRIBUTE_NORMAL,nullptr)};
    if (!handle) winrt::throw_last_error();
    DWORD count{};
    winrt::check_bool(WriteFile(handle.get(),bytes.data(),DWORD(bytes.size()),&count,nullptr));
    if (count != bytes.size()) throw_hresult(E_FAIL);
}
}
