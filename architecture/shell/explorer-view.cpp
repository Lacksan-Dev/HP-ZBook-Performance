// A minimal host for the actual Windows Shell Explorer Browser control.
// Probe the same readiness signal used for the Rust window (title + visibility).
#include <windows.h>
#include <shobjidl.h>
#include <shlobj.h>
#include <shlwapi.h>
#include <wrl/client.h>
#include <string>
#pragma comment(lib,"ole32.lib")
#pragma comment(lib,"shell32.lib")
#pragma comment(lib,"user32.lib")
#pragma comment(lib,"uuid.lib")
using Microsoft::WRL::ComPtr;
int run(const wchar_t *path) {
    ComPtr<IExplorerBrowser> browser;
    if (FAILED(CoCreateInstance(CLSID_ExplorerBrowser, nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(&browser)))) return 2;
    HWND host = CreateWindowExW(0,L"STATIC",L"Shell view",WS_VISIBLE|WS_CAPTION|WS_SYSMENU|WS_MINIMIZEBOX,
        60,60,860,580,nullptr,nullptr,GetModuleHandle(nullptr),nullptr);
    if (!host) return 3;
    RECT rect = {12,58,832,528};
    FOLDERSETTINGS options = {FVM_LIST, FWF_NOHEADERINALLVIEWS};
    if (FAILED(browser->Initialize(host,&rect,&options))) return 4;
    browser->SetOptions(EBO_NOPERSISTVIEWSTATE);
    PIDLIST_ABSOLUTE pidl = ILCreateFromPathW(path);
    HRESULT hr = pidl ? browser->BrowseToIDList(pidl,SBSP_ABSOLUTE) : E_FAIL;
    CoTaskMemFree(pidl);
    int result=5;
    if (SUCCEEDED(hr)) {
        MSG msg{};
        SetTimer(host,1,10,nullptr);
        ULONGLONG start=GetTickCount64();
        while (IsWindow(host) && GetMessageW(&msg,nullptr,0,0)>0) {
            if (msg.message==WM_CLOSE && msg.hwnd==host) break;
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
            if (result && msg.message==WM_TIMER) {
                ComPtr<IFolderView> view;
                int count=0;
                if (SUCCEEDED(browser->GetCurrentView(IID_PPV_ARGS(&view))) &&
                    SUCCEEDED(view->ItemCount(SVGIO_ALLVIEW,&count)) && count==128) {
                    UpdateWindow(host);
                    SetWindowTextW(host,(std::wstring(L"Explorer control | ")+path).c_str());
                    result=0;
                } else if (GetTickCount64()-start>10000) break;
            }
        }
    }
    browser->Destroy();
    DestroyWindow(host);
    return result;
}
int WINAPI wWinMain(HINSTANCE,HINSTANCE,PWSTR,int){
    int n=0;
    auto args=CommandLineToArgvW(GetCommandLineW(),&n);
    if (!args || n!=2 || FAILED(OleInitialize(nullptr))) return 1;
    int code=run(args[1]);
    OleUninitialize();
    LocalFree(args);
    return code;
}
