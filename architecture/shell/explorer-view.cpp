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
// History mode lets the probe drive the real Shell travel log. Each query
// requires both the expected folder PIDL and the expected item count.
bool matches(IFolderView *view,const std::wstring &path){
    ComPtr<IPersistFolder2> folder;
    if (FAILED(view->GetFolder(IID_PPV_ARGS(&folder)))) return false;
    PIDLIST_ABSOLUTE actual=nullptr;
    if (FAILED(folder->GetCurFolder(&actual))) return false;
    PIDLIST_ABSOLUTE expected=ILCreateFromPathW(path.c_str());
    bool same=actual && expected && ILIsEqual(actual,expected);
    CoTaskMemFree(expected);
    CoTaskMemFree(actual);
    return same;
}
int run(const wchar_t *path,bool history,bool startup,bool grid) {
    ComPtr<IExplorerBrowser> browser;
    if (FAILED(CoCreateInstance(CLSID_ExplorerBrowser, nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(&browser)))) return 2;
    HWND host = CreateWindowExW(0,L"STATIC",L"Shell view",WS_VISIBLE|WS_CAPTION|WS_SYSMENU|WS_MINIMIZEBOX,
        60,60,860,580,nullptr,nullptr,GetModuleHandle(nullptr),nullptr);
    if (!host) return 3;
    RECT rect = {12,grid ? 96 : 58,832,482};
    FOLDERSETTINGS options = {grid ? FVM_ICON : FVM_LIST, FWF_NOHEADERINALLVIEWS};
    if (FAILED(browser->Initialize(host,&rect,&options))) return 4;
    browser->SetOptions(EBO_NOPERSISTVIEWSTATE);
    PIDLIST_ABSOLUTE pidl = ILCreateFromPathW(path);
    HRESULT hr = pidl ? browser->BrowseToIDList(pidl,SBSP_ABSOLUTE) : E_FAIL;
    CoTaskMemFree(pidl);
    int result=5;
    if (SUCCEEDED(hr)) {
        MSG msg{};
        std::wstring child=std::wstring(path)+L"\\Child";
        std::wstring target=path;
        int expectedCount=startup ? 16384 : 128;
        SetTimer(host,1,10,nullptr);
        ULONGLONG start=GetTickCount64();
        while (IsWindow(host) && GetMessageW(&msg,nullptr,0,0)>0) {
            if (msg.message==WM_CLOSE && msg.hwnd==host) break;
            if (startup && msg.hwnd==host && msg.message==WM_APP+123) {
                SetPropW(host,L"Lacksan.Probe.Pumped",reinterpret_cast<HANDLE>(1));
                continue;
            }
            // Direct navigation uses only known fixture paths.
            bool direct=msg.message==WM_APP+122;
            if (history && msg.hwnd==host && result==0 &&
                (direct || (msg.message==WM_SYSKEYDOWN && (msg.wParam==VK_LEFT || msg.wParam==VK_RIGHT)) ||
                 (msg.message==WM_KEYDOWN && msg.wParam==VK_RETURN))) {
                bool absolute=direct || msg.message==WM_KEYDOWN;
                bool parent=direct ? msg.wParam==0 : msg.wParam==VK_LEFT;
                bool largeFolder=direct && msg.wParam==2;
                target=largeFolder ? std::wstring(path)+L"\\Branch\\Large" : (parent ? std::wstring(path) : child);
                expectedCount=largeFolder ? 2048 : (parent ? 128 : 64);
                if (direct && msg.wParam==3) {
                    target=std::wstring(path)+L"\\Branch\\Huge";
                    expectedCount=16384;
                }
                auto dest=absolute ? ILCreateFromPathW(target.c_str()) : nullptr;
                UINT flags=absolute ? SBSP_ABSOLUTE : (parent ? SBSP_NAVIGATEBACK : SBSP_NAVIGATEFORWARD);
                hr=(absolute && !dest) ? E_FAIL : browser->BrowseToIDList(dest,flags);
                CoTaskMemFree(dest);
                if (FAILED(hr)) { result=6; break; }
                result=7;
                start=GetTickCount64();
                continue;
            }
            // Observe spontaneous changes only. Never call Refresh or navigate here.
            if (history && result==0 && msg.hwnd==host && msg.message==WM_APP+121) {
                ComPtr<IFolderView> view;
                int count=0;
                if (SUCCEEDED(browser->GetCurrentView(IID_PPV_ARGS(&view))) &&
                    SUCCEEDED(view->ItemCount(SVGIO_ALLVIEW,&count)) &&
                    count==static_cast<int>(msg.wParam)) {
                    SetPropW(host,L"Lacksan.Test.Observed",reinterpret_cast<HANDLE>(msg.lParam));
                }
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
            if (result && (msg.message==WM_TIMER || ((history || grid) && msg.message==WM_APP+120))) {
                ComPtr<IFolderView> view;
                int count=0;
                UINT mode=0;
                if (SUCCEEDED(browser->GetCurrentView(IID_PPV_ARGS(&view))) &&
                    SUCCEEDED(view->ItemCount(SVGIO_ALLVIEW,&count)) && count==expectedCount &&
                    (!(history || startup || grid) || matches(view.Get(),target)) &&
                    (!grid || (SUCCEEDED(view->GetCurrentViewMode(&mode)) && mode==FVM_ICON))) {
                    UpdateWindow(host);
                    SetWindowTextW(host,(std::wstring(L"Explorer control | ")+target).c_str());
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
    if (!args || (n!=2 && n!=3) || FAILED(OleInitialize(nullptr))) return 1;
    int code=run(args[1],n==3 && std::wstring(args[2])==L"--history",
                 n==3 && std::wstring(args[2])==L"--startup-large",
                 n==3 && std::wstring(args[2])==L"--desktop");
    OleUninitialize();
    LocalFree(args);
    return code;
}
