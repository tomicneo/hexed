//! What well-known numbers and names mean.
use std::{collections::HashMap, sync::OnceLock};

const KERNEL32: &str = "LoadLibraryA LoadLibraryW LoadLibraryExA LoadLibraryExW GetProcAddress GetModuleHandleA GetModuleHandleW GetModuleFileNameA GetModuleFileNameW \
VirtualAlloc VirtualAllocEx VirtualProtect VirtualProtectEx VirtualFree VirtualFreeEx VirtualQuery VirtualQueryEx CreateProcessA CreateProcessW CreateProcessInternalW WinExec ExitProcess ExitThread TerminateProcess TerminateThread \
CreateThread CreateRemoteThread CreateRemoteThreadEx ResumeThread SuspendThread OpenProcess OpenThread GetCurrentProcess GetCurrentProcessId GetCurrentThread GetCurrentThreadId GetThreadContext SetThreadContext QueueUserAPC \
ReadProcessMemory WriteProcessMemory CreateFileA CreateFileW ReadFile WriteFile CloseHandle DeleteFileA DeleteFileW CopyFileA CopyFileW MoveFileA MoveFileW MoveFileExA MoveFileExW GetFileSize GetFileSizeEx SetFilePointer SetFilePointerEx \
CreateFileMappingA CreateFileMappingW MapViewOfFile UnmapViewOfFile GetTempPathA GetTempPathW GetTempFileNameA GetTempFileNameW GetSystemDirectoryA GetSystemDirectoryW GetWindowsDirectoryA GetWindowsDirectoryW \
FindFirstFileA FindFirstFileW FindNextFileA FindNextFileW FindClose SetFileAttributesA SetFileAttributesW GetFileAttributesA GetFileAttributesW CreateDirectoryA CreateDirectoryW RemoveDirectoryA RemoveDirectoryW \
CreateMutexA CreateMutexW OpenMutexA OpenMutexW CreateEventA CreateEventW WaitForSingleObject WaitForSingleObjectEx WaitForMultipleObjects Sleep SleepEx GetTickCount GetTickCount64 QueryPerformanceCounter \
GetLastError SetLastError IsDebuggerPresent CheckRemoteDebuggerPresent OutputDebugStringA OutputDebugStringW SetUnhandledExceptionFilter UnhandledExceptionFilter AddVectoredExceptionHandler \
CreateToolhelp32Snapshot Process32First Process32FirstW Process32Next Process32NextW Thread32First Thread32Next Module32First Module32FirstW Module32Next Module32NextW \
GetVersion GetVersionExA GetVersionExW GetSystemInfo GetNativeSystemInfo GetComputerNameA GetComputerNameW GetCommandLineA GetCommandLineW GetEnvironmentVariableA GetEnvironmentVariableW GetStartupInfoA GetStartupInfoW \
HeapAlloc HeapFree HeapCreate HeapReAlloc GetProcessHeap LocalAlloc LocalFree GlobalAlloc GlobalFree GlobalLock GlobalUnlock lstrlenA lstrlenW lstrcpyA lstrcpyW lstrcatA lstrcatW lstrcmpA lstrcmpiA lstrcmpiW \
CreatePipe PeekNamedPipe CreateNamedPipeA CreateNamedPipeW ConnectNamedPipe FindResourceA FindResourceW LoadResource SizeofResource LockResource FreeLibrary DeviceIoControl IsWow64Process FlushInstructionCache \
WideCharToMultiByte MultiByteToWideChar GetSystemTime GetLocalTime GetSystemTimeAsFileTime GetFullPathNameA GetFullPathNameW GetLogicalDriveStringsA GetLogicalDriveStringsW GetDriveTypeA GetDriveTypeW GetStdHandle AllocConsole FreeConsole \
InitializeCriticalSection EnterCriticalSection LeaveCriticalSection TlsAlloc TlsGetValue TlsSetValue ConvertThreadToFiber CreateFiber SwitchToFiber GetExitCodeProcess GetExitCodeThread DuplicateHandle SetErrorMode";
const NTDLL: &str = "NtAllocateVirtualMemory NtProtectVirtualMemory NtWriteVirtualMemory NtReadVirtualMemory NtFreeVirtualMemory NtQueryVirtualMemory NtCreateThreadEx NtOpenProcess NtOpenThread NtClose NtCreateSection NtOpenSection NtMapViewOfSection NtUnmapViewOfSection \
NtQueryInformationProcess NtSetInformationProcess NtQueryInformationThread NtSetInformationThread NtQuerySystemInformation NtResumeThread NtSuspendThread NtQueueApcThread NtQueueApcThreadEx NtGetContextThread NtSetContextThread NtTerminateProcess NtTerminateThread \
NtDelayExecution NtWaitForSingleObject NtCreateFile NtOpenFile NtReadFile NtWriteFile NtDeviceIoControlFile NtQueryInformationFile NtSetInformationFile NtCreateKey NtOpenKey NtSetValueKey NtQueryValueKey NtContinue NtTestAlert NtAlertResumeThread \
NtCreateUserProcess NtCreateProcess NtCreateProcessEx NtOpenProcessToken NtAdjustPrivilegesToken NtFlushInstructionCache NtQueryObject NtRaiseHardError NtShutdownSystem NtLoadDriver NtSignalAndWaitForSingleObject NtSetContextThread NtProtectVirtualMemory \
LdrLoadDll LdrGetProcedureAddress LdrGetDllHandle LdrUnloadDll RtlMoveMemory RtlZeroMemory RtlCreateUserThread RtlExitUserThread RtlExitUserProcess RtlInitUnicodeString RtlInitAnsiString RtlAnsiStringToUnicodeString RtlFreeUnicodeString RtlAllocateHeap RtlFreeHeap RtlReAllocateHeap RtlCreateHeap \
RtlDecompressBuffer RtlGetVersion RtlAdjustPrivilege RtlCreateProcessParametersEx RtlAddVectoredExceptionHandler RtlRemoveVectoredExceptionHandler RtlLookupFunctionEntry RtlVirtualUnwind RtlCaptureContext RtlRestoreContext RtlUserThreadStart RtlAddFunctionTable \
RtlQueueWorkItem RtlRegisterWait RtlCreateTimer RtlCreateTimerQueue RtlDeleteTimerQueue RtlDosPathNameToNtPathName_U DbgBreakPoint DbgUiRemoteBreakin EtwEventWrite KiUserExceptionDispatcher ZwAllocateVirtualMemory ZwProtectVirtualMemory ZwClose ZwUnmapViewOfSection ZwQuerySystemInformation \
memcpy memset strlen strcmp _stricmp wcslen TpAllocWork TpPostWork TpReleaseWork SystemFunction032";
const WS2_32: &str = "WSAStartup WSACleanup WSASocketA WSASocketW WSAConnect WSAGetLastError WSAIoctl WSARecv WSASend socket connect bind listen accept send recv sendto recvfrom closesocket select shutdown ioctlsocket setsockopt gethostbyname gethostname getaddrinfo freeaddrinfo inet_addr inet_ntoa htons";
const WININET: &str = "InternetOpenA InternetOpenW InternetConnectA InternetConnectW InternetOpenUrlA InternetOpenUrlW InternetReadFile InternetCloseHandle InternetSetOptionA InternetSetOptionW InternetQueryOptionA HttpOpenRequestA HttpOpenRequestW HttpSendRequestA HttpSendRequestW HttpQueryInfoA HttpQueryInfoW HttpAddRequestHeadersA";
const WINHTTP: &str = "WinHttpOpen WinHttpConnect WinHttpOpenRequest WinHttpSendRequest WinHttpReceiveResponse WinHttpReadData WinHttpQueryDataAvailable WinHttpCloseHandle WinHttpSetOption WinHttpQueryHeaders WinHttpAddRequestHeaders WinHttpGetIEProxyConfigForCurrentUser WinHttpGetProxyForUrl";
const ADVAPI32: &str = "RegOpenKeyA RegOpenKeyW RegOpenKeyExA RegOpenKeyExW RegSetValueExA RegSetValueExW RegQueryValueExA RegQueryValueExW RegCreateKeyExA RegCreateKeyExW RegDeleteKeyA RegDeleteKeyW RegDeleteValueA RegDeleteValueW RegCloseKey RegEnumKeyExA RegEnumKeyExW RegEnumValueA RegEnumValueW \
OpenProcessToken AdjustTokenPrivileges LookupPrivilegeValueA LookupPrivilegeValueW GetTokenInformation GetUserNameA GetUserNameW OpenSCManagerA OpenSCManagerW CreateServiceA CreateServiceW StartServiceA StartServiceW OpenServiceA OpenServiceW ControlService DeleteService \
CryptAcquireContextA CryptAcquireContextW CryptGenRandom CryptCreateHash CryptHashData CryptDeriveKey CryptGetHashParam CryptEncrypt CryptDecrypt CryptImportKey CryptExportKey CryptDestroyKey CryptDestroyHash CryptReleaseContext CryptGenKey SystemFunction032 SystemFunction033 ImpersonateLoggedOnUser DuplicateTokenEx CreateProcessAsUserW CreateProcessWithLogonW CreateProcessWithTokenW";
const USER32: &str = "MessageBoxA MessageBoxW FindWindowA FindWindowW FindWindowExA FindWindowExW GetForegroundWindow GetWindowTextA GetWindowTextW ShowWindow SetWindowsHookExA SetWindowsHookExW UnhookWindowsHookEx CallNextHookEx GetAsyncKeyState GetKeyState GetKeyboardState GetMessageA GetMessageW PeekMessageA PeekMessageW DispatchMessageA DispatchMessageW TranslateMessage \
SendMessageA SendMessageW PostMessageA PostMessageW GetWindowThreadProcessId AttachThreadInput GetDC ReleaseDC GetSystemMetrics OpenClipboard GetClipboardData SetClipboardData EmptyClipboard CloseClipboard EnumWindows GetCursorPos wsprintfA wsprintfW RegisterClassExA RegisterClassExW CreateWindowExA CreateWindowExW DefWindowProcA DefWindowProcW";
const SHELL32: &str = "ShellExecuteA ShellExecuteW ShellExecuteExA ShellExecuteExW SHGetFolderPathA SHGetFolderPathW URLDownloadToFileA URLDownloadToFileW CoInitialize CoInitializeEx CoCreateInstance CoUninitialize CoTaskMemFree";

const MODULES: [(&str, &str); 8] = [
    ("kernel32.dll", KERNEL32),
    ("ntdll.dll", NTDLL),
    ("ws2_32.dll", WS2_32),
    ("wininet.dll", WININET),
    ("winhttp.dll", WINHTTP),
    ("advapi32.dll", ADVAPI32),
    ("user32.dll", USER32),
    ("shell32.dll", SHELL32),
];

fn ror13(b: impl Iterator<Item = u8>) -> u32 {
    b.fold(0, |h: u32, c| h.rotate_right(13).wrapping_add(c as u32))
}

/// The API a hash constant stands for, and the algorithm.
pub fn api_hash(v: u32) -> Option<(&'static str, &'static str)> {
    static TABLE: OnceLock<HashMap<u32, (&'static str, &'static str)>> = OnceLock::new();
    let t = TABLE.get_or_init(|| {
        let mut m = HashMap::with_capacity(8192);
        for (dll, names) in MODULES {
            let nul = |b: u8| [b, 0];
            let module = ror13(dll.bytes().map(|b| b.to_ascii_uppercase()).chain([0]).flat_map(nul));
            for n in names.split_ascii_whitespace() {
                let b = || n.bytes();
                for (algo, h) in [
                    ("ROR-13", ror13(b())),
                    ("ROR-13 with the terminator", ror13(b().chain([0]))),
                    ("Metasploit block_api, ROR-13 of module and name", module.wrapping_add(ror13(b().chain([0])))),
                    ("djb2", b().fold(5381, |h: u32, c| h.wrapping_mul(33).wrapping_add(c as u32))),
                    ("djb2 of the lower-case name", b().fold(5381, |h: u32, c| h.wrapping_mul(33).wrapping_add(c.to_ascii_lowercase() as u32))),
                    ("djb2 of the upper-case name", b().fold(5381, |h: u32, c| h.wrapping_mul(33).wrapping_add(c.to_ascii_uppercase() as u32))),
                    ("djb2 with XOR", b().fold(5381, |h: u32, c| h.wrapping_mul(33) ^ c as u32)),
                    ("sdbm", b().fold(0, |h: u32, c| h.wrapping_mul(65599).wrapping_add(c as u32))),
                    ("FNV-1a", b().fold(0x811C_9DC5, |h: u32, c| (h ^ c as u32).wrapping_mul(0x0100_0193))),
                    ("CRC-32", crc32fast::hash(n.as_bytes())),
                ] {
                    // Short names hash to small numbers that ordinary code uses.
                    if h >= 0x0010_0000 {
                        m.entry(h).or_insert((n, algo));
                    }
                }
            }
        }
        m
    });
    t.get(&v).copied()
}

/// Exports that these libraries only offer by number.
pub fn ordinal(dll: &str, n: u32) -> Option<&'static str> {
    let dll = dll.to_ascii_lowercase();
    let t: &[(u32, &str)] = match dll.strip_suffix(".dll").unwrap_or(&dll) {
        "oleaut32" => &[
            (2, "SysAllocString"), (3, "SysReAllocString"), (4, "SysAllocStringLen"), (5, "SysReAllocStringLen"), (6, "SysFreeString"), (7, "SysStringLen"), (8, "VariantInit"), (9, "VariantClear"),
            (10, "VariantCopy"), (11, "VariantCopyInd"), (12, "VariantChangeType"), (15, "SafeArrayCreate"), (16, "SafeArrayDestroy"), (17, "SafeArrayGetDim"), (18, "SafeArrayGetElemsize"),
            (19, "SafeArrayGetUBound"), (20, "SafeArrayGetLBound"), (23, "SafeArrayAccessData"), (24, "SafeArrayUnaccessData"), (25, "SafeArrayGetElement"), (26, "SafeArrayPutElement"),
            (147, "VariantChangeTypeEx"), (149, "SysStringByteLen"), (150, "SysAllocStringByteLen"), (161, "LoadTypeLib"), (200, "GetErrorInfo"), (201, "SetErrorInfo"), (202, "CreateErrorInfo"),
        ],
        "ws2_32" | "wsock32" => &[
            (1, "accept"), (2, "bind"), (3, "closesocket"), (4, "connect"), (5, "getpeername"), (6, "getsockname"), (7, "getsockopt"), (8, "htonl"), (9, "htons"), (10, "ioctlsocket"), (11, "inet_addr"),
            (12, "inet_ntoa"), (13, "listen"), (14, "ntohl"), (15, "ntohs"), (16, "recv"), (17, "recvfrom"), (18, "select"), (19, "send"), (20, "sendto"), (21, "setsockopt"), (22, "shutdown"), (23, "socket"),
            (51, "gethostbyaddr"), (52, "gethostbyname"), (55, "getservbyname"), (57, "gethostname"), (111, "WSAGetLastError"), (112, "WSASetLastError"), (115, "WSAStartup"), (116, "WSACleanup"),
        ],
        _ => return None,
    };
    t.binary_search_by_key(&n, |x| x.0).ok().map(|i| t[i].1)
}

/// The API that compilers inline as a read of this TEB or KPCR field.
pub fn inlined(field: &str, write: bool) -> Option<&'static str> {
    Some(match (field, write) {
        ("LastErrorValue", false) => "GetLastError",
        ("LastErrorValue", true) => "SetLastError",
        ("ClientId.UniqueProcess", false) => "GetCurrentProcessId",
        ("ClientId.UniqueThread", false) => "GetCurrentThreadId",
        ("KPRCB.CurrentThread", false) => "KeGetCurrentThread",
        ("KPCR.CurrentPrcb", false) => "KeGetCurrentPrcb",
        _ => return None,
    })
}

/// APIs worth pointing out, by name without the A or W suffix, and what they do.
const NOTABLE: &[(&str, &str)] = &[
    ("AdjustTokenPrivileges", "changes privileges"),
    ("BCryptDecrypt", "decrypts"),
    ("BCryptEncrypt", "encrypts"),
    ("CheckRemoteDebuggerPresent", "looks for a debugger"),
    ("ControlService", "controls a service"),
    ("CreateProcess", "starts a process"),
    ("CreateProcessAsUser", "starts a process"),
    ("CreateRemoteThread", "runs code in another process"),
    ("CreateRemoteThreadEx", "runs code in another process"),
    ("CreateService", "installs a service"),
    ("CryptDecrypt", "decrypts"),
    ("CryptEncrypt", "encrypts"),
    ("CryptUnprotectData", "decrypts user secrets"),
    ("CryptUnprotectMemory", "decrypts memory"),
    ("DebugBreak", "breaks into a debugger"),
    ("DeleteFile", "deletes a file"),
    ("DeleteService", "removes a service"),
    ("DeviceIoControl", "talks to a driver"),
    ("ExitProcess", "ends the process"),
    ("ExitThread", "ends the thread"),
    ("ExitWindowsEx", "shuts Windows down"),
    ("GetProcAddress", "resolves an API"),
    ("HttpSendRequest", "sends an HTTP request"),
    ("InitiateSystemShutdownEx", "shuts Windows down"),
    ("InternetOpenUrl", "fetches a URL"),
    ("IsDebuggerPresent", "looks for a debugger"),
    ("KeBugCheckEx", "stops the system"),
    ("LoadLibrary", "loads a module"),
    ("LoadLibraryEx", "loads a module"),
    ("LogonUser", "logs a user on"),
    ("NtAllocateVirtualMemory", "allocates memory"),
    ("NtCreateThreadEx", "starts a thread"),
    ("NtLoadDriver", "loads a driver"),
    ("NtProtectVirtualMemory", "changes memory protection"),
    ("NtQueryInformationProcess", "inspects a process"),
    ("NtSetInformationThread", "changes a thread"),
    ("NtTerminateProcess", "ends a process"),
    ("NtUnmapViewOfSection", "unmaps an image"),
    ("NtWriteVirtualMemory", "writes to another process"),
    ("OpenProcess", "opens a process"),
    ("QueueUserAPC", "queues code on a thread"),
    ("ReadProcessMemory", "reads another process"),
    ("RegDeleteKey", "deletes a registry key"),
    ("RegDeleteValue", "deletes a registry value"),
    ("RegSetValueEx", "writes the registry"),
    ("SetThreadContext", "redirects a thread"),
    ("SetWindowsHookEx", "installs a hook"),
    ("ShellExecute", "launches a program"),
    ("ShellExecuteEx", "launches a program"),
    ("StartService", "starts a service"),
    ("TerminateProcess", "ends a process"),
    ("URLDownloadToFile", "downloads a file"),
    ("VirtualAllocEx", "allocates in another process"),
    ("VirtualProtect", "changes memory protection"),
    ("VirtualProtectEx", "changes memory protection"),
    ("WinExec", "starts a process"),
    ("WinHttpSendRequest", "sends an HTTP request"),
    ("WriteProcessMemory", "writes to another process"),
    ("abort", "ends the process"),
    ("connect", "opens a connection"),
    ("dlopen", "loads a module"),
    ("dlsym", "resolves a symbol"),
    ("execve", "replaces the process"),
    ("execvp", "replaces the process"),
    ("exit", "ends the process"),
    ("fork", "forks"),
    ("mprotect", "changes memory protection"),
    ("ptrace", "traces a process"),
    ("recv", "receives data"),
    ("send", "sends data"),
    ("system", "runs a shell command"),
];

/// Name without the A/W suffix, a PLT marker or an `Zw` prefix.
pub fn stem(name: &str) -> &str {
    let n = name.strip_suffix("@plt").unwrap_or(name);
    match n.as_bytes() {
        [.., b, b'A' | b'W'] if b.is_ascii_lowercase() || n.ends_with("ExA") || n.ends_with("ExW") => &n[..n.len() - 1],
        _ => n,
    }
}

/// How many arguments well-known functions take: those with more than four, and common ones
/// with fewer.
const ARITY: &[(&str, usize)] = &[
    ("AccessCheck", 8), ("AdjustTokenPrivileges", 6), ("AssocQueryString", 6), ("BCryptCreateHash", 7), ("BCryptDecrypt", 10),
    ("BCryptDeriveKeyPBKDF2", 9), ("BCryptEncrypt", 10), ("BCryptExportKey", 7), ("BCryptGenerateSymmetricKey", 7), ("BCryptGetProperty", 6),
    ("BCryptImportKey", 9), ("BCryptImportKeyPair", 7), ("BCryptSetProperty", 5), ("CallNamedPipe", 7), ("CallWindowProc", 5),
    ("ChangeServiceConfig", 11), ("CloseHandle", 1), ("CoCreateInstance", 5), ("CoCreateInstanceEx", 6), ("CoInitializeSecurity", 9),
    ("CoRegisterClassObject", 5), ("CoTaskMemAlloc", 1), ("CoTaskMemFree", 1), ("CoUninitialize", 0), ("CompareString", 6), ("CompareStringEx", 9),
    ("CompareStringOrdinal", 5), ("CreateDialogParam", 5), ("CreateFile", 7), ("CreateFileMapping", 6), ("CreateFileMappingNuma", 7),
    ("CreateFont", 14), ("CreateIoCompletionPort", 4), ("CreateNamedPipe", 8), ("CreateProcess", 10), ("CreateProcessAsUser", 11),
    ("CreateProcessWithLogon", 11), ("CreateProcessWithToken", 9), ("CreateRemoteThread", 7), ("CreateRemoteThreadEx", 8), ("CreateService", 13),
    ("CreateThread", 6), ("CreateTimerQueueTimer", 7), ("CreateWindowEx", 12), ("CredUIPromptForCredentials", 10), ("CryptAcquireContext", 5),
    ("CryptBinaryToString", 5), ("CryptCreateHash", 5), ("CryptDecrypt", 6), ("CryptDeriveKey", 5), ("CryptEncrypt", 7), ("CryptExportKey", 6),
    ("CryptGetHashParam", 5), ("CryptImportKey", 6), ("CryptProtectData", 7), ("CryptStringToBinary", 7), ("CryptUnprotectData", 7),
    ("DeleteCriticalSection", 1), ("DeviceIoControl", 8), ("DialogBoxParam", 5), ("DrawText", 5), ("DrawTextEx", 6), ("DuplicateHandle", 7),
    ("EnterCriticalSection", 1), ("EnumServicesStatusEx", 10), ("EtwTraceMessage", 4), ("ExFreePool", 1), ("ExFreePoolWithTag", 2), ("ExtTextOut", 8),
    ("FindFirstFileEx", 6), ("FindWindowEx", 4), ("FltRegisterFilter", 3), ("FormatMessage", 7), ("FreeLibrary", 1), ("GetCurrentProcess", 0),
    ("GetCurrentProcessId", 0), ("GetCurrentThreadId", 0), ("GetDateFormat", 6), ("GetDiskFreeSpace", 5), ("GetDlgItem", 2),
    ("GetFileVersionInfo", 4), ("GetLastError", 0), ("GetModuleHandle", 1), ("GetPrivateProfileString", 6), ("GetProcAddress", 2),
    ("GetProcessHeap", 0), ("GetProfileString", 5), ("GetTickCount", 0), ("GetTimeFormat", 6), ("GetTokenInformation", 5),
    ("GetVolumeInformation", 8), ("HeapAlloc", 3), ("HeapFree", 3), ("HeapSize", 3), ("HttpOpenRequest", 8), ("HttpQueryInfo", 5),
    ("HttpSendRequest", 5), ("InitializeSecurityDescriptor", 2), ("InternetConnect", 8), ("InternetOpen", 5), ("InternetOpenUrl", 6),
    ("IoCreateDevice", 7), ("IoRegisterDeviceInterface", 4), ("KeBugCheckEx", 5), ("LCMapString", 6), ("LeaveCriticalSection", 1), ("LoadImage", 6),
    ("LoadLibrary", 1), ("LoadLibraryEx", 3), ("LocalFree", 1), ("LogonUser", 6), ("LookupAccountName", 7), ("LookupAccountSid", 7),
    ("MapViewOfFile", 5), ("MapViewOfFileEx", 6), ("MessageBoxEx", 5), ("MultiByteToWideChar", 6), ("NCryptCreatePersistedKey", 6),
    ("NCryptImportKey", 8), ("NCryptOpenKey", 5), ("NCryptSetProperty", 5), ("NtAllocateVirtualMemory", 6), ("NtCreateFile", 11), ("NtCreateKey", 7),
    ("NtCreateSection", 7), ("NtCreateThreadEx", 11), ("NtDeviceIoControlFile", 10), ("NtMapViewOfSection", 10), ("NtOpenFile", 6),
    ("NtProtectVirtualMemory", 5), ("NtQueryInformationFile", 5), ("NtQueryInformationProcess", 5), ("NtQueryValueKey", 6), ("NtReadFile", 9),
    ("NtReadVirtualMemory", 5), ("NtSetInformationFile", 5), ("NtSetValueKey", 6), ("NtWriteFile", 9), ("NtWriteVirtualMemory", 5),
    ("OutputDebugString", 1), ("PropertySheet", 1), ("ReadFile", 5), ("ReadProcessMemory", 5), ("RegCloseKey", 1), ("RegCreateKeyEx", 9),
    ("RegCreateKeyTransacted", 11), ("RegEnumKeyEx", 8), ("RegEnumValue", 8), ("RegGetValue", 7), ("RegLoadMUIString", 7),
    ("RegNotifyChangeKeyValue", 5), ("RegOpenKeyEx", 5), ("RegOpenKeyTransacted", 7), ("RegQueryInfoKey", 12), ("RegQueryValueEx", 6),
    ("RegSetKeyValue", 6), ("RegSetValueEx", 6), ("ReportEvent", 9), ("RpcServerUseProtseqEp", 4), ("RpcStringBindingCompose", 6),
    ("RpcStringBindingParse", 6), ("RtlInitUnicodeString", 2), ("RtlQueryRegistryValues", 5), ("RtlWriteRegistryValue", 6), ("SHGetFileInfo", 5),
    ("SHGetFolderPath", 5), ("SHGetFolderPathAndSubDir", 6), ("SHGetValue", 6), ("SHRegGetValue", 7), ("SHSetValue", 6), ("SearchPath", 6),
    ("SendMessageCallback", 6), ("SendMessageTimeout", 7), ("SetEvent", 1), ("SetFilePointer", 4), ("SetLastError", 1), ("SetWindowPos", 7),
    ("SetupDiGetClassDevsEx", 7), ("SetupDiGetDeviceProperty", 8), ("SetupDiGetDeviceRegistryProperty", 7), ("ShellExecute", 6),
    ("StartServiceCtrlDispatcher", 1), ("SysAllocString", 1), ("SysFreeString", 1), ("TextOut", 5), ("VirtualAlloc", 4), ("VirtualAllocEx", 5),
    ("VirtualAllocExNuma", 6), ("VirtualProtectEx", 5), ("WSAIoctl", 9), ("WSASocket", 6), ("WSAStringToAddress", 5), ("WaitForSingleObject", 2),
    ("WideCharToMultiByte", 8), ("WinHttpOpen", 5), ("WinHttpOpenRequest", 7), ("WinHttpQueryHeaders", 6), ("WinHttpSendRequest", 7),
    ("WriteConsole", 5), ("WriteFile", 5), ("WritePrivateProfileString", 4), ("WriteProcessMemory", 5), ("ZwAllocateVirtualMemory", 6),
    ("ZwCreateFile", 11), ("ZwCreateKey", 7), ("ZwCreateSection", 7), ("ZwDeviceIoControlFile", 10), ("ZwMapViewOfSection", 10), ("ZwOpenFile", 6),
    ("ZwProtectVirtualMemory", 5), ("ZwQueryInformationFile", 5), ("ZwQueryInformationProcess", 5), ("ZwQueryValueKey", 6), ("ZwReadFile", 9),
    ("ZwSetInformationFile", 5), ("ZwSetValueKey", 6), ("ZwWriteFile", 9), ("_CxxThrowException", 2), ("_o_free", 1), ("_o_malloc", 1),
    ("_stricmp", 2), ("_wcsicmp", 2), ("free", 1), ("lstrcmp", 2), ("lstrcmpi", 2), ("lstrlen", 1), ("malloc", 1), ("memcmp", 3), ("memcpy", 3),
    ("memmove", 3), ("memset", 3), ("sqlite3_exec", 5), ("sqlite3_prepare_v2", 5), ("strcmp", 2), ("strlen", 1), ("wcscmp", 2), ("wcslen", 1),
];

/// Most arguments that a call to `name` can be said to pass. What lies on the stack where a
/// fifth would be is left over from something else unless the function has one.
pub fn arity(name: &str) -> usize {
    let s = stem(name);
    ARITY.binary_search_by(|p| p.0.cmp(s)).map_or(4, |i| ARITY[i].1)
}

#[cfg(test)]
pub fn arity_is_sorted() -> bool {
    ARITY.is_sorted_by(|a, b| a.0 < b.0)
}

pub fn notable(name: &str) -> Option<&'static str> {
    let s = stem(name);
    NOTABLE.binary_search_by(|p| p.0.cmp(s)).ok().map(|i| NOTABLE[i].1)
}

fn protection(v: u64) -> Option<String> {
    let base = match v & 0xFF {
        0x01 => "PAGE_NOACCESS",
        0x02 => "PAGE_READONLY",
        0x04 => "PAGE_READWRITE",
        0x08 => "PAGE_WRITECOPY",
        0x10 => "PAGE_EXECUTE",
        0x20 => "PAGE_EXECUTE_READ",
        0x40 => "PAGE_EXECUTE_READWRITE",
        0x80 => "PAGE_EXECUTE_WRITECOPY",
        _ => return None,
    };
    Some(if v & 0x100 != 0 { format!("{base} | PAGE_GUARD") } else { base.into() })
}

fn flags(v: u64, table: &[(u64, &str)]) -> Option<String> {
    let mut left = v;
    let mut out = vec![];
    for &(bit, name) in table {
        if left & bit == bit {
            left &= !bit;
            out.push(name);
        }
    }
    (left == 0 && !out.is_empty()).then(|| out.join(" | "))
}

/// Four printable characters, as pool tags are.
pub fn tag(v: u64) -> Option<String> {
    let b = (v as u32).to_le_bytes();
    (v >> 32 == 0 && b.iter().all(|c| (0x20..0x7F).contains(c)) && b.iter().any(u8::is_ascii_alphabetic)).then(|| format!("'{}'", b.map(|c| c as char).iter().collect::<String>()))
}

/// Meaning of a constant passed as argument `n` to a known API.
pub fn argument(name: &str, n: usize, v: u64) -> Option<String> {
    let hkey = || {
        let k = v as u32;
        (v == k as u64 || v == k as i32 as u64).then_some(())?;
        Some(["HKEY_CLASSES_ROOT", "HKEY_CURRENT_USER", "HKEY_LOCAL_MACHINE", "HKEY_USERS"].get(k.checked_sub(0x8000_0000)? as usize)?.to_string())
    };
    let access = || {
        if v == 0x1F_FFFF || v == 0x1F_0FFF {
            return Some("PROCESS_ALL_ACCESS".into());
        }
        flags(
            v,
            &[
                (0x1, "PROCESS_TERMINATE"),
                (0x2, "PROCESS_CREATE_THREAD"),
                (0x8, "PROCESS_VM_OPERATION"),
                (0x10, "PROCESS_VM_READ"),
                (0x20, "PROCESS_VM_WRITE"),
                (0x40, "PROCESS_DUP_HANDLE"),
                (0x200, "PROCESS_SET_INFORMATION"),
                (0x400, "PROCESS_QUERY_INFORMATION"),
                (0x1000, "PROCESS_QUERY_LIMITED_INFORMATION"),
                (0x10_0000, "SYNCHRONIZE"),
            ],
        )
    };
    let alloc = || flags(v, &[(0x1000, "MEM_COMMIT"), (0x2000, "MEM_RESERVE"), (0x10_0000, "MEM_TOP_DOWN"), (0x2000_0000, "MEM_LARGE_PAGES")]);
    let information = || {
        Some(
            match v {
                0x07 => "ProcessDebugPort",
                0x1E => "ProcessDebugObjectHandle",
                0x1F => "ProcessDebugFlags",
                0x1A => "ProcessWow64Information",
                0x1B => "ProcessImageFileName",
                0x00 => "ProcessBasicInformation",
                _ => return None,
            }
            .to_string(),
        )
    };
    match (stem(name), n) {
        ("VirtualAlloc", 3) | ("VirtualProtect", 2) | ("VirtualAllocEx", 4) | ("VirtualProtectEx", 3) | ("NtProtectVirtualMemory" | "ZwProtectVirtualMemory", 3) | ("NtAllocateVirtualMemory" | "ZwAllocateVirtualMemory", 5) => protection(v),
        ("VirtualAlloc", 2) | ("VirtualAllocEx", 3) | ("NtAllocateVirtualMemory" | "ZwAllocateVirtualMemory", 4) => alloc(),
        ("RegOpenKeyEx" | "RegOpenKey" | "RegCreateKeyEx" | "RegCreateKey" | "RegDeleteKey" | "RegDeleteKeyEx" | "RegGetValue" | "RegDeleteTree" | "RegSetKeyValue" | "RegLoadKey" | "SHGetValue" | "SHSetValue", 0) => hkey(),
        ("OpenProcess", 0) => access(),
        ("CreateFile", 1) => flags(v, &[(0x8000_0000, "GENERIC_READ"), (0x4000_0000, "GENERIC_WRITE"), (0x2000_0000, "GENERIC_EXECUTE"), (0x1000_0000, "GENERIC_ALL"), (0x1_0000, "DELETE")]),
        ("CreateFile", 4) => Some(["CREATE_NEW", "CREATE_ALWAYS", "OPEN_EXISTING", "OPEN_ALWAYS", "TRUNCATE_EXISTING"].get(v.checked_sub(1)? as usize)?.to_string()),
        ("CreateProcess", 5) if v & 4 != 0 => Some("CREATE_SUSPENDED".into()),
        ("NtQueryInformationProcess" | "ZwQueryInformationProcess", 1) => information(),
        ("NtSetInformationThread" | "ZwSetInformationThread", 1) if v == 0x11 => Some("ThreadHideFromDebugger".into()),
        ("NtQuerySystemInformation" | "ZwQuerySystemInformation", 0) if v == 0x23 => Some("SystemKernelDebuggerInformation".into()),
        ("NtQuerySystemInformation" | "ZwQuerySystemInformation", 0) if v == 5 => Some("SystemProcessInformation".into()),
        ("ExAllocatePoolWithTag" | "ExAllocatePool2" | "ExAllocatePool3" | "ExAllocatePoolWithQuotaTag" | "ExAllocatePoolWithTagPriority", 2) | ("ExFreePoolWithTag", 1) => tag(v),
        ("KeBugCheckEx" | "KeBugCheck", 0) => Some(format!("bug check 0x{v:X}")),
        ("SetErrorMode", 0) if v == 0x8007 => None,
        ("ptrace", 0) => Some(["PTRACE_TRACEME", "PTRACE_PEEKTEXT", "PTRACE_PEEKDATA"].get(v as usize)?.to_string()),
        ("dlopen", 1) => flags(v, &[(1, "RTLD_LAZY"), (2, "RTLD_NOW"), (0x100, "RTLD_GLOBAL")]),
        _ => None,
    }
}

/// Whether a library function compares its first two arguments.
pub fn compares(name: &str) -> bool {
    let n = name.strip_suffix("@plt").unwrap_or(name).trim_start_matches('_').to_ascii_lowercase();
    let n = n.strip_prefix('l').unwrap_or(&n);
    let n = n.strip_suffix(['a', 'w']).filter(|_| n.starts_with("strcmp")).unwrap_or(n);
    matches!(n, "strcmp" | "strcmpi" | "stricmp" | "strncmp" | "strnicmp" | "strcoll" | "wcscmp" | "wcsicmp" | "wcsncmp" | "wcsnicmp" | "memcmp" | "strcasecmp")
}

/// Library calls that reveal a debugger or an analyst, with the argument that makes them do so.
pub fn debug_check(name: &str, arg: Option<&str>) -> Option<&'static str> {
    Some(match (name.strip_suffix("@plt").unwrap_or(name), arg) {
        ("IsDebuggerPresent", _) => "asks whether a debugger is attached",
        ("CheckRemoteDebuggerPresent", _) => "asks whether a debugger is attached",
        ("NtQueryInformationProcess" | "ZwQueryInformationProcess", Some("ProcessDebugPort" | "ProcessDebugObjectHandle" | "ProcessDebugFlags")) => "is only useful for finding a debugger",
        ("NtSetInformationThread" | "ZwSetInformationThread", Some("ThreadHideFromDebugger")) => "stops a debugger from seeing this thread",
        ("NtQuerySystemInformation" | "ZwQuerySystemInformation", Some("SystemKernelDebuggerInformation")) => "asks whether a kernel debugger is attached",
        ("ptrace", Some("PTRACE_TRACEME")) => "fails when a debugger is already attached",
        _ => return None,
    })
}

/// Field name and whether reading it is a debugger check.
pub fn peb(o: u32, wide: bool) -> Option<(&'static str, bool)> {
    let o = if wide {
        o
    } else {
        match o {
            0x02 => 0x02,
            0x08 => 0x10,
            0x0C => 0x18,
            0x10 => 0x20,
            0x18 => 0x30,
            0x68 => 0xBC,
            0x64 => 0xB8,
            0xA4 => 0x118,
            0xA8 => 0x11C,
            0xAC => 0x120,
            0x1D4 => 0x2C0,
            _ => return None,
        }
    };
    Some(match o {
        0x02 => ("BeingDebugged", true),
        0x10 => ("ImageBaseAddress", false),
        0x18 => ("Ldr", false),
        0x20 => ("ProcessParameters", false),
        0x30 => ("ProcessHeap", false),
        0xB8 => ("NumberOfProcessors", false),
        0xBC => ("NtGlobalFlag", true),
        0x118 => ("OSMajorVersion", false),
        0x11C => ("OSMinorVersion", false),
        0x120 => ("OSBuildNumber", false),
        0x2C0 => ("SessionId", false),
        _ => return None,
    })
}

pub fn teb(o: u32, wide: bool, kernel: bool) -> Option<&'static str> {
    if kernel {
        return match (wide, o) {
            (true, 0x188) | (false, 0x124) => Some("KPRCB.CurrentThread"),
            (true, 0x20) => Some("KPCR.CurrentPrcb"),
            _ => None,
        };
    }
    Some(match (wide, o) {
        (true, 0x40) | (false, 0x20) => "ClientId.UniqueProcess",
        (true, 0x48) | (false, 0x24) => "ClientId.UniqueThread",
        (true, 0x68) | (false, 0x34) => "LastErrorValue",
        (true, 0x1250) | (false, 0xBF4) => "LastStatusValue",
        (true, 0x08) | (false, 0x04) => "StackBase",
        (true, 0x10) | (false, 0x08) => "StackLimit",
        _ => return None,
    })
}

pub fn shared(o: u32) -> Option<(&'static str, bool)> {
    Some(match o {
        0x000 => ("TickCountLowDeprecated", false),
        0x004 => ("TickCountMultiplier", false),
        0x008..0x014 => ("InterruptTime", false),
        0x014..0x020 => ("SystemTime", false),
        0x020..0x02C => ("TimeZoneBias", false),
        0x030 => ("NtSystemRoot", false),
        0x260 => ("NtBuildNumber", false),
        0x264 => ("NtProductType", false),
        0x26C => ("NtMajorVersion", false),
        0x270 => ("NtMinorVersion", false),
        0x274..0x2B4 => ("ProcessorFeatures", false),
        0x2D4 => ("KdDebuggerEnabled", true),
        0x2D5 => ("MitigationPolicies", false),
        0x2D8 => ("ActiveConsoleId", false),
        0x2F0 => ("SharedDataFlags", false),
        0x300 => ("QpcFrequency", false),
        0x308 => ("SystemCall", false),
        0x320..0x32C => ("TickCount", false),
        0x330 => ("Cookie", false),
        0x3B8 => ("QpcBias", false),
        0x3C0 => ("ActiveProcessorCount", false),
        0x3C6 => ("QpcBypassEnabled", false),
        0x3D8 => ("XState.EnabledFeatures", false),
        _ => return None,
    })
}

pub fn fast_fail(c: u64) -> Option<&'static str> {
    Some(match c {
        0 => "legacy /GS violation",
        1 => "VTGUARD_CHECK_FAILURE",
        2 => "STACK_COOKIE_CHECK_FAILURE",
        3 => "CORRUPT_LIST_ENTRY",
        4 => "INCORRECT_STACK",
        5 => "INVALID_ARG",
        6 => "GS_COOKIE_INIT",
        7 => "FATAL_APP_EXIT",
        8 => "RANGE_CHECK_FAILURE",
        9 => "UNSAFE_REGISTRY_ACCESS",
        10 => "GUARD_ICALL_CHECK_FAILURE",
        11 => "GUARD_WRITE_CHECK_FAILURE",
        12 => "INVALID_FIBER_SWITCH",
        13 => "INVALID_SET_OF_CONTEXT",
        14 => "INVALID_REFERENCE_COUNT",
        18 => "INVALID_JUMP_BUFFER",
        19 => "MRDATA_MODIFIED",
        20 => "CERTIFICATION_FAILURE",
        21 => "INVALID_EXCEPTION_CHAIN",
        22 => "CRYPTO_LIBRARY",
        23 => "INVALID_CALL_IN_DLL_CALLOUT",
        24 => "INVALID_IMAGE_BASE",
        25 => "DLOAD_PROTECTION_FAILURE",
        26 => "UNSAFE_EXTENSION_CALL",
        _ => return None,
    })
}

pub fn cpuid(leaf: u32) -> Option<&'static str> {
    Some(match leaf {
        0 => "vendor string and highest leaf",
        1 => "family, model and feature bits",
        2 | 4 => "cache parameters",
        7 => "extended features such as AVX2 and SHA",
        0xD => "XSAVE state size",
        0x14 => "processor trace",
        0x15 => "TSC frequency",
        0x16 => "clock frequency",
        0x4000_0000 => "hypervisor vendor string",
        0x4000_0001 => "hypervisor interface",
        0x4000_0002..=0x4000_00FF => "hypervisor features",
        0x8000_0000 => "highest extended leaf",
        0x8000_0001 => "extended feature bits",
        0x8000_0002..=0x8000_0004 => "brand string",
        0x8000_0007 => "invariant TSC",
        0x8000_0008 => "address widths",
        _ => return None,
    })
}

pub fn linux_syscall(nr: u64, arm: bool) -> Option<&'static str> {
    const X64: &[(u64, &str)] = &[
        (0, "read"), (1, "write"), (2, "open"), (3, "close"), (5, "fstat"), (8, "lseek"), (9, "mmap"), (10, "mprotect"), (11, "munmap"), (12, "brk"), (13, "rt_sigaction"), (14, "rt_sigprocmask"),
        (15, "rt_sigreturn"), (16, "ioctl"), (24, "sched_yield"), (32, "dup"), (33, "dup2"), (35, "nanosleep"), (39, "getpid"), (41, "socket"), (42, "connect"), (43, "accept"), (44, "sendto"),
        (45, "recvfrom"), (49, "bind"), (50, "listen"), (56, "clone"), (57, "fork"), (58, "vfork"), (59, "execve"), (60, "exit"), (61, "wait4"), (62, "kill"), (63, "uname"), (72, "fcntl"), (87, "unlink"),
        (89, "readlink"), (101, "ptrace"), (102, "getuid"), (131, "sigaltstack"), (157, "prctl"), (158, "arch_prctl"), (186, "gettid"), (200, "tkill"), (201, "time"), (202, "futex"), (218, "set_tid_address"),
        (228, "clock_gettime"), (230, "clock_nanosleep"), (231, "exit_group"), (234, "tgkill"), (257, "openat"), (302, "prlimit64"), (318, "getrandom"), (319, "memfd_create"), (322, "execveat"), (332, "statx"), (334, "rseq"), (435, "clone3"),
    ];
    const A64: &[(u64, &str)] = &[
        (29, "ioctl"), (56, "openat"), (57, "close"), (62, "lseek"), (63, "read"), (64, "write"), (93, "exit"), (94, "exit_group"), (98, "futex"), (101, "nanosleep"), (113, "clock_gettime"), (117, "ptrace"),
        (129, "kill"), (131, "tgkill"), (134, "rt_sigaction"), (135, "rt_sigprocmask"), (139, "rt_sigreturn"), (160, "uname"), (167, "prctl"), (172, "getpid"), (178, "gettid"), (198, "socket"), (200, "bind"),
        (201, "listen"), (203, "connect"), (214, "brk"), (215, "munmap"), (220, "clone"), (221, "execve"), (222, "mmap"), (226, "mprotect"), (278, "getrandom"), (279, "memfd_create"),
    ];
    let t = if arm { A64 } else { X64 };
    t.binary_search_by_key(&nr, |x| x.0).ok().map(|i| t[i].1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_match_published_values() {
        // From public write-ups of ROR-13 shellcode and Metasploit's block_api.
        for (v, name) in [(0xEC0E4E8E, "LoadLibraryA"), (0x7C0DFCAA, "GetProcAddress"), (0x91AFCA54, "VirtualAlloc"), (0x0726774C, "LoadLibraryA"), (0xE553A458, "VirtualAlloc"), (0x876F8B31, "WinExec"), (0x56A2B5F0, "ExitProcess")] {
            assert_eq!(api_hash(v).map(|h| h.0), Some(name), "{v:08X}");
        }
        assert!(api_hash(0x8000_0000).is_none() && api_hash(0xC000_0005).is_none() && api_hash(0x811C_9DC5).is_none());
    }

    #[test]
    fn tables_are_sorted() {
        assert!(NOTABLE.is_sorted_by_key(|p| p.0));
        assert_eq!(notable("CreateProcessW"), Some("starts a process"));
        assert_eq!(notable("RegSetValueExW"), Some("writes the registry"));
        assert_eq!(notable("dlsym@plt"), Some("resolves a symbol"));
        assert_eq!(notable("HeapFree"), None);
        for n in 0..500 {
            let _ = (linux_syscall(n, false), linux_syscall(n, true));
        }
        assert_eq!((linux_syscall(59, false), linux_syscall(221, true)), (Some("execve"), Some("execve")));
    }

    #[test]
    fn arguments() {
        assert_eq!(argument("VirtualProtect", 2, 0x40).as_deref(), Some("PAGE_EXECUTE_READWRITE"));
        assert_eq!(argument("RegOpenKeyExW", 0, 0xFFFF_FFFF_8000_0002).as_deref(), Some("HKEY_LOCAL_MACHINE"));
        assert_eq!(argument("ExAllocatePoolWithTag", 2, 0x7346_744E).as_deref(), Some("'NtFs'"));
        assert_eq!(argument("VirtualProtect", 2, 0), None);
    }
}
