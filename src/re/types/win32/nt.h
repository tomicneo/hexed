// NT internals that the SDK does not document, or documents with the interesting parts removed.
// Layouts are those of Windows 10 2004 to Windows 11 24H2; older builds have shorter tails.

typedef struct _UNICODE_STRING { USHORT Length; USHORT MaximumLength; PWSTR Buffer; } UNICODE_STRING;
typedef struct _STRING { USHORT Length; USHORT MaximumLength; PSTR Buffer; } STRING;
typedef STRING ANSI_STRING;
typedef STRING OEM_STRING;
typedef STRING UTF8_STRING;
typedef struct _STRING32 { USHORT Length; USHORT MaximumLength; ULONG Buffer; } STRING32;
typedef struct _STRING64 { USHORT Length; USHORT MaximumLength; ULONGLONG Buffer; } STRING64;
typedef STRING32 UNICODE_STRING32;
typedef STRING64 UNICODE_STRING64;
typedef struct _LIST_ENTRY { struct _LIST_ENTRY *Flink; struct _LIST_ENTRY *Blink; } LIST_ENTRY;
typedef struct _SINGLE_LIST_ENTRY { struct _SINGLE_LIST_ENTRY *Next; } SINGLE_LIST_ENTRY;
typedef struct LIST_ENTRY32 { DWORD Flink; DWORD Blink; } LIST_ENTRY32;
typedef struct LIST_ENTRY64 { ULONGLONG Flink; ULONGLONG Blink; } LIST_ENTRY64;
typedef struct _CLIENT_ID { HANDLE UniqueProcess; HANDLE UniqueThread; } CLIENT_ID;
typedef struct _CLIENT_ID32 { ULONG UniqueProcess; ULONG UniqueThread; } CLIENT_ID32;
typedef struct _CLIENT_ID64 { ULONGLONG UniqueProcess; ULONGLONG UniqueThread; } CLIENT_ID64;
typedef struct _TIME_FIELDS { SHORT Year, Month, Day, Hour, Minute, Second, Milliseconds, Weekday; } TIME_FIELDS;
typedef struct _OBJECT_ATTRIBUTES { ULONG Length; HANDLE RootDirectory; UNICODE_STRING *ObjectName; OBJECT_FLAGS Attributes; PVOID SecurityDescriptor; PVOID SecurityQualityOfService; } OBJECT_ATTRIBUTES;
typedef struct _IO_STATUS_BLOCK { union { NTSTATUS Status; PVOID Pointer; }; ULONG_PTR Information; } IO_STATUS_BLOCK;

typedef struct _RTL_BALANCED_NODE {
    union { struct _RTL_BALANCED_NODE *Children[2]; struct { struct _RTL_BALANCED_NODE *Left; struct _RTL_BALANCED_NODE *Right; }; };
    union { UCHAR Red : 1; UCHAR Balance : 2; ULONG_PTR ParentValue; };
} RTL_BALANCED_NODE;
typedef struct _RTL_RB_TREE { RTL_BALANCED_NODE *Root; union { UCHAR Encoded : 1; RTL_BALANCED_NODE *Min; }; } RTL_RB_TREE;
typedef struct _RTL_AVL_TREE { RTL_BALANCED_NODE *Root; } RTL_AVL_TREE;
typedef struct _RTL_SPLAY_LINKS { struct _RTL_SPLAY_LINKS *Parent; struct _RTL_SPLAY_LINKS *LeftChild; struct _RTL_SPLAY_LINKS *RightChild; } RTL_SPLAY_LINKS;
typedef struct _RTL_BITMAP { ULONG SizeOfBitMap; ULONG *Buffer; } RTL_BITMAP;
typedef union _RTL_RUN_ONCE { PVOID Ptr; ULONG_PTR Value; ULONG_PTR State : 2; } RTL_RUN_ONCE;
typedef RTL_RUN_ONCE INIT_ONCE;
typedef struct _RTL_SRWLOCK { union { struct { ULONG_PTR Locked : 1; ULONG_PTR Waiting : 1; ULONG_PTR Waking : 1; ULONG_PTR MultipleShared : 1;
#ifdef _WIN64
    ULONG_PTR Shared : 60;
#else
    ULONG_PTR Shared : 28;
#endif
    }; ULONG_PTR Value; PVOID Ptr; }; } RTL_SRWLOCK;
typedef RTL_SRWLOCK SRWLOCK;
typedef struct _RTL_CONDITION_VARIABLE { PVOID Ptr; } RTL_CONDITION_VARIABLE;
typedef RTL_CONDITION_VARIABLE CONDITION_VARIABLE;
typedef struct _RTL_CRITICAL_SECTION_DEBUG { USHORT Type; USHORT CreatorBackTraceIndex; struct _RTL_CRITICAL_SECTION *CriticalSection; LIST_ENTRY(RTL_CRITICAL_SECTION_DEBUG, ProcessLocksList) ProcessLocksList; ULONG EntryCount; ULONG ContentionCount; ULONG Flags; USHORT CreatorBackTraceIndexHigh; USHORT SpareUSHORT; } RTL_CRITICAL_SECTION_DEBUG;
typedef struct _RTL_CRITICAL_SECTION { RTL_CRITICAL_SECTION_DEBUG *DebugInfo; LONG LockCount; LONG RecursionCount; HANDLE OwningThread; HANDLE LockSemaphore; ULONG_PTR SpinCount; } RTL_CRITICAL_SECTION;
typedef RTL_CRITICAL_SECTION CRITICAL_SECTION;
typedef RTL_CRITICAL_SECTION_DEBUG CRITICAL_SECTION_DEBUG;

// Loader.
typedef struct _PEB_LDR_DATA { ULONG Length; BOOLEAN Initialized; HANDLE SsHandle; LIST_ENTRY(LDR_DATA_TABLE_ENTRY, InLoadOrderLinks) InLoadOrderModuleList; LIST_ENTRY(LDR_DATA_TABLE_ENTRY, InMemoryOrderLinks) InMemoryOrderModuleList; LIST_ENTRY(LDR_DATA_TABLE_ENTRY, InInitializationOrderLinks) InInitializationOrderModuleList; PVOID EntryInProgress; BOOLEAN ShutdownInProgress; HANDLE ShutdownThreadId; } PEB_LDR_DATA;
typedef enum _LDR_DLL_LOAD_REASON { LoadReasonStaticDependency, LoadReasonStaticForwarderDependency, LoadReasonDynamicForwarderDependency, LoadReasonDelayloadDependency, LoadReasonDynamicLoad, LoadReasonAsImageLoad, LoadReasonAsDataLoad, LoadReasonEnclavePrimary, LoadReasonEnclaveDependency, LoadReasonPatchImage, LoadReasonUnknown = -1 } LDR_DLL_LOAD_REASON;
typedef enum _LDR_DDAG_STATE { LdrModulesMerged = -5, LdrModulesInitError = -4, LdrModulesSnapError = -3, LdrModulesUnloaded = -2, LdrModulesUnloading = -1, LdrModulesPlaceHolder = 0, LdrModulesMapping, LdrModulesMapped, LdrModulesWaitingForDependencies, LdrModulesSnapping, LdrModulesSnapped, LdrModulesCondensed, LdrModulesReadyToInit, LdrModulesInitializing, LdrModulesReadyToRun } LDR_DDAG_STATE;
typedef struct _LDR_SERVICE_TAG_RECORD { struct _LDR_SERVICE_TAG_RECORD *Next; ULONG ServiceTag; } LDR_SERVICE_TAG_RECORD;
typedef struct _LDRP_CSLIST { SINGLE_LIST_ENTRY *Tail; } LDRP_CSLIST;
typedef struct _LDR_DDAG_NODE { LIST_ENTRY(LDR_DATA_TABLE_ENTRY, NodeModuleLink) Modules; LDR_SERVICE_TAG_RECORD *ServiceTagList; ULONG LoadCount; ULONG LoadWhileUnloadingCount; ULONG LowestLink; LDRP_CSLIST Dependencies; LDRP_CSLIST IncomingDependencies; LDR_DDAG_STATE State; SINGLE_LIST_ENTRY CondenseLink; ULONG PreorderNumber; } LDR_DDAG_NODE;
enum __bitmask LDR_ENTRY_FLAGS : ULONG { PackagedBinary = 1, MarkedForRemoval = 2, ImageDll = 4, LoadNotificationsSent = 8, TelemetryEntryProcessed = 0x10, ProcessStaticImport = 0x20, InLegacyLists = 0x40, InIndexes = 0x80, ShimDll = 0x100, InExceptionTable = 0x200, LoadInProgress = 0x1000, LoadConfigProcessed = 0x2000, EntryProcessed = 0x4000, ProtectDelayLoad = 0x8000, DontCallForThreads = 0x40000, ProcessAttachCalled = 0x80000, ProcessAttachFailed = 0x100000, CorDeferredValidate = 0x200000, CorImage = 0x400000, DontRelocate = 0x800000, CorILOnly = 0x1000000, ChpeImage = 0x2000000, Redirected = 0x10000000, CompatDatabaseProcessed = 0x80000000 };
typedef struct _LDR_DATA_TABLE_ENTRY {
    LIST_ENTRY(LDR_DATA_TABLE_ENTRY, InLoadOrderLinks) InLoadOrderLinks;
    LIST_ENTRY(LDR_DATA_TABLE_ENTRY, InMemoryOrderLinks) InMemoryOrderLinks;
    LIST_ENTRY(LDR_DATA_TABLE_ENTRY, InInitializationOrderLinks) InInitializationOrderLinks;
    IMAGE_DOS_HEADER *DllBase;
    void (*EntryPoint)(void);
    ULONG SizeOfImage;
    UNICODE_STRING FullDllName;
    UNICODE_STRING BaseDllName;
    LDR_ENTRY_FLAGS Flags;
    USHORT ObsoleteLoadCount;
    USHORT TlsIndex;
    LIST_ENTRY(LDR_DATA_TABLE_ENTRY, HashLinks) HashLinks;
    time32_t TimeDateStamp;
    struct _ACTIVATION_CONTEXT *EntryPointActivationContext;
    PVOID Lock;
    LDR_DDAG_NODE *DdagNode;
    LIST_ENTRY(LDR_DATA_TABLE_ENTRY, NodeModuleLink) NodeModuleLink;
    struct _LDRP_LOAD_CONTEXT *LoadContext;
    PVOID ParentDllBase;
    PVOID SwitchBackContext;
    RTL_BALANCED_NODE BaseAddressIndexNode;
    RTL_BALANCED_NODE MappingInfoIndexNode;
    PVOID OriginalBase;
    filetime_t LoadTime;
    ULONG BaseNameHashValue;
    LDR_DLL_LOAD_REASON LoadReason;
    ULONG ImplicitPathOptions;
    ULONG ReferenceCount;
    ULONG DependentLoadFlags;
    UCHAR SigningLevel;
} LDR_DATA_TABLE_ENTRY;

// Process and thread environment.
typedef struct _CURDIR { UNICODE_STRING DosPath; HANDLE Handle; } CURDIR;
typedef struct _RTL_DRIVE_LETTER_CURDIR { USHORT Flags; USHORT Length; ULONG TimeStamp; STRING DosPath; } RTL_DRIVE_LETTER_CURDIR;
typedef struct _RTL_USER_PROCESS_PARAMETERS {
    ULONG MaximumLength;
    ULONG Length;
    hex32 Flags;
    hex32 DebugFlags;
    HANDLE ConsoleHandle;
    ULONG ConsoleFlags;
    HANDLE StandardInput;
    HANDLE StandardOutput;
    HANDLE StandardError;
    CURDIR CurrentDirectory;
    UNICODE_STRING DllPath;
    UNICODE_STRING ImagePathName;
    UNICODE_STRING CommandLine;
    PWSTR Environment;
    ULONG StartingX;
    ULONG StartingY;
    ULONG CountX;
    ULONG CountY;
    ULONG CountCharsX;
    ULONG CountCharsY;
    ULONG FillAttribute;
    STARTUP_FLAGS WindowFlags;
    ULONG ShowWindowFlags;
    UNICODE_STRING WindowTitle;
    UNICODE_STRING DesktopInfo;
    UNICODE_STRING ShellInfo;
    UNICODE_STRING RuntimeData;
    RTL_DRIVE_LETTER_CURDIR CurrentDirectores[32];
    ULONG_PTR EnvironmentSize;
    ULONG_PTR EnvironmentVersion;
    PVOID PackageDependencyData;
    ULONG ProcessGroupId;
    ULONG LoaderThreads;
    UNICODE_STRING RedirectionDllName;
} RTL_USER_PROCESS_PARAMETERS;

typedef struct _API_SET_NAMESPACE { ULONG Version; ULONG Size; ULONG Flags; ULONG Count; ROOT(API_SET_NAMESPACE_ENTRY[Count]) EntryOffset; ROOT(API_SET_HASH_ENTRY[Count]) HashOffset; ULONG HashFactor; } API_SET_NAMESPACE;
typedef struct _API_SET_HASH_ENTRY { hex32 Hash; ULONG Index; } API_SET_HASH_ENTRY;
typedef struct _API_SET_NAMESPACE_ENTRY { ULONG Flags; ROOT(WCHAR[NameLength / 2]) NameOffset; ULONG NameLength; ULONG HashedLength; ROOT(API_SET_VALUE_ENTRY[ValueCount]) ValueOffset; ULONG ValueCount; } API_SET_NAMESPACE_ENTRY;
typedef struct _API_SET_VALUE_ENTRY { ULONG Flags; ROOT(WCHAR[NameLength / 2]) NameOffset; ULONG NameLength; ROOT(WCHAR[ValueLength / 2]) ValueOffset; ULONG ValueLength; } API_SET_VALUE_ENTRY;
typedef struct _LEAP_SECOND_DATA { BOOLEAN Enabled; ULONG Count; filetime_t Data[1]; } LEAP_SECOND_DATA;
enum __bitmask GLOBAL_FLAGS : ULONG { FLG_STOP_ON_EXCEPTION = 1, FLG_SHOW_LDR_SNAPS = 2, FLG_DEBUG_INITIAL_COMMAND = 4, FLG_STOP_ON_HUNG_GUI = 8, FLG_HEAP_ENABLE_TAIL_CHECK = 0x10, FLG_HEAP_ENABLE_FREE_CHECK = 0x20, FLG_HEAP_VALIDATE_PARAMETERS = 0x40, FLG_HEAP_VALIDATE_ALL = 0x80, FLG_APPLICATION_VERIFIER = 0x100, FLG_POOL_ENABLE_TAGGING = 0x400, FLG_HEAP_ENABLE_TAGGING = 0x800, FLG_USER_STACK_TRACE_DB = 0x1000, FLG_KERNEL_STACK_TRACE_DB = 0x2000, FLG_MAINTAIN_OBJECT_TYPELIST = 0x4000, FLG_HEAP_ENABLE_TAG_BY_DLL = 0x8000, FLG_DISABLE_STACK_EXTENSION = 0x10000, FLG_ENABLE_CSRDEBUG = 0x20000, FLG_ENABLE_KDEBUG_SYMBOL_LOAD = 0x40000, FLG_DISABLE_PAGE_KERNEL_STACKS = 0x80000, FLG_ENABLE_SYSTEM_CRIT_BREAKS = 0x100000, FLG_HEAP_DISABLE_COALESCING = 0x200000, FLG_ENABLE_CLOSE_EXCEPTIONS = 0x400000, FLG_ENABLE_EXCEPTION_LOGGING = 0x800000, FLG_ENABLE_HANDLE_TYPE_TAGGING = 0x1000000, FLG_HEAP_PAGE_ALLOCS = 0x2000000, FLG_DEBUG_INITIAL_COMMAND_EX = 0x4000000, FLG_DISABLE_DBGPRINT = 0x8000000 };

typedef struct _PEB {
    BOOLEAN InheritedAddressSpace;
    BOOLEAN ReadImageFileExecOptions;
    BOOLEAN BeingDebugged;
    union { UCHAR BitField; struct { UCHAR ImageUsesLargePages : 1; UCHAR IsProtectedProcess : 1; UCHAR IsImageDynamicallyRelocated : 1; UCHAR SkipPatchingUser32Forwarders : 1; UCHAR IsPackagedProcess : 1; UCHAR IsAppContainer : 1; UCHAR IsProtectedProcessLight : 1; UCHAR IsLongPathAwareProcess : 1; }; };
    HANDLE Mutant;
    PVOID ImageBaseAddress;
    PEB_LDR_DATA *Ldr;
    RTL_USER_PROCESS_PARAMETERS *ProcessParameters;
    PVOID SubSystemData;
    PVOID ProcessHeap;
    RTL_CRITICAL_SECTION *FastPebLock;
    PVOID AtlThunkSListPtr;
    HANDLE IFEOKey;
    union { hex32 CrossProcessFlags; struct { ULONG ProcessInJob : 1; ULONG ProcessInitializing : 1; ULONG ProcessUsingVEH : 1; ULONG ProcessUsingVCH : 1; ULONG ProcessUsingFTH : 1; ULONG ProcessPreviouslyThrottled : 1; ULONG ProcessCurrentlyThrottled : 1; ULONG ProcessImagesHotPatched : 1; ULONG ReservedBits0 : 24; }; };
    union { PVOID KernelCallbackTable; PVOID UserSharedInfoPtr; };
    ULONG SystemReserved;
    ULONG AtlThunkSListPtr32;
    API_SET_NAMESPACE *ApiSetMap;
    ULONG TlsExpansionCounter;
    RTL_BITMAP *TlsBitmap;
    hex32 TlsBitmapBits[2];
    PVOID ReadOnlySharedMemoryBase;
    PVOID SharedData;
    PVOID *ReadOnlyStaticServerData;
    PVOID AnsiCodePageData;
    PVOID OemCodePageData;
    PVOID UnicodeCaseTableData;
    ULONG NumberOfProcessors;
    GLOBAL_FLAGS NtGlobalFlag;
    LARGE_INTEGER CriticalSectionTimeout;
    ULONG_PTR HeapSegmentReserve;
    ULONG_PTR HeapSegmentCommit;
    ULONG_PTR HeapDeCommitTotalFreeThreshold;
    ULONG_PTR HeapDeCommitFreeBlockThreshold;
    ULONG NumberOfHeaps;
    ULONG MaximumNumberOfHeaps;
    struct _HEAP *(*ProcessHeaps)[NumberOfHeaps];
    PVOID GdiSharedHandleTable;
    PVOID ProcessStarterHelper;
    ULONG GdiDCAttributeList;
    RTL_CRITICAL_SECTION *LoaderLock;
    ULONG OSMajorVersion;
    ULONG OSMinorVersion;
    USHORT OSBuildNumber;
    USHORT OSCSDVersion;
    VER_PLATFORM OSPlatformId;
    ULONG ImageSubsystem;
    ULONG ImageSubsystemMajorVersion;
    ULONG ImageSubsystemMinorVersion;
    KAFFINITY ActiveProcessAffinityMask;
    ULONG GdiHandleBuffer[GDI_HANDLE_BUFFER_SIZE];
    void (*PostProcessInitRoutine)(void);
    RTL_BITMAP *TlsExpansionBitmap;
    hex32 TlsExpansionBitmapBits[32];
    ULONG SessionId;
    hex64 AppCompatFlags;
    hex64 AppCompatFlagsUser;
    PVOID pShimData;
    PVOID AppCompatInfo;
    UNICODE_STRING CSDVersion;
    struct _ACTIVATION_CONTEXT_DATA *ActivationContextData;
    PVOID ProcessAssemblyStorageMap;
    struct _ACTIVATION_CONTEXT_DATA *SystemDefaultActivationContextData;
    PVOID SystemAssemblyStorageMap;
    ULONG_PTR MinimumStackCommit;
    PVOID FlsCallback;
    LIST_ENTRY FlsListHead;
    PVOID FlsBitmap;
    hex32 FlsBitmapBits[4];
    ULONG FlsHighIndex;
    PVOID WerRegistrationData;
    PVOID WerShipAssertPtr;
    PVOID pUnused;
    PVOID pImageHeaderHash;
    union { hex32 TracingFlags; struct { ULONG HeapTracingEnabled : 1; ULONG CritSecTracingEnabled : 1; ULONG LibLoaderTracingEnabled : 1; ULONG SpareTracingBits : 29; }; };
    ULONGLONG CsrServerReadOnlySharedMemoryBase;
    ULONG_PTR TppWorkerpListLock;
    LIST_ENTRY TppWorkerpList;
    PVOID WaitOnAddressHashTable[128];
    PVOID TelemetryCoverageHeader;
    ULONG CloudFileFlags;
    ULONG CloudFileDiagFlags;
    BYTE PlaceholderCompatibilityMode;
    BYTE PlaceholderCompatibilityModeReserved[7];
    LEAP_SECOND_DATA *LeapSecondData;
    union { hex32 LeapSecondFlags; struct { ULONG SixtySecondEnabled : 1; ULONG Reserved : 31; }; };
    hex32 NtGlobalFlag2;
} PEB;

typedef struct _EXCEPTION_REGISTRATION_RECORD { struct _EXCEPTION_REGISTRATION_RECORD *Next; int (*Handler)(void); } EXCEPTION_REGISTRATION_RECORD;
typedef struct _NT_TIB { EXCEPTION_REGISTRATION_RECORD *ExceptionList; PVOID StackBase; PVOID StackLimit; PVOID SubSystemTib; union { PVOID FiberData; ULONG Version; }; PVOID ArbitraryUserPointer; struct _NT_TIB *Self; } NT_TIB;
typedef struct _RTL_ACTIVATION_CONTEXT_STACK_FRAME { struct _RTL_ACTIVATION_CONTEXT_STACK_FRAME *Previous; struct _ACTIVATION_CONTEXT *ActivationContext; ULONG Flags; } RTL_ACTIVATION_CONTEXT_STACK_FRAME;
typedef struct _ACTIVATION_CONTEXT_STACK { RTL_ACTIVATION_CONTEXT_STACK_FRAME *ActiveFrame; LIST_ENTRY FrameListCache; ULONG Flags; ULONG NextCookieSequenceNumber; ULONG StackId; } ACTIVATION_CONTEXT_STACK;
typedef struct _GDI_TEB_BATCH { ULONG Offset : 31; ULONG HasRenderingCommand : 1; ULONG_PTR HDC; ULONG Buffer[310]; } GDI_TEB_BATCH;
typedef struct _TEB_ACTIVE_FRAME_CONTEXT { ULONG Flags; PSTR FrameName; } TEB_ACTIVE_FRAME_CONTEXT;
typedef struct _TEB_ACTIVE_FRAME { ULONG Flags; struct _TEB_ACTIVE_FRAME *Previous; TEB_ACTIVE_FRAME_CONTEXT *Context; } TEB_ACTIVE_FRAME;
typedef struct _PROCESSOR_NUMBER { WORD Group; BYTE Number; BYTE Reserved; } PROCESSOR_NUMBER;

typedef struct _TEB {
    NT_TIB NtTib;
    PVOID EnvironmentPointer;
    CLIENT_ID ClientId;
    HANDLE ActiveRpcHandle;
    PVOID ThreadLocalStoragePointer;
    PEB *ProcessEnvironmentBlock;
    WIN32_ERROR LastErrorValue;
    ULONG CountOfOwnedCriticalSections;
    PVOID CsrClientThread;
    PVOID Win32ThreadInfo;
    ULONG User32Reserved[26];
    ULONG UserReserved[5];
    PVOID WOW32Reserved;
    LCID CurrentLocale;
    ULONG FpSoftwareStatusRegister;
    PVOID ReservedForDebuggerInstrumentation[16];
#ifdef _WIN64
    PVOID SystemReserved1[30];
#else
    PVOID SystemReserved1[26];
#endif
    CHAR PlaceholderCompatibilityMode;
    BOOLEAN PlaceholderHydrationAlwaysExplicit;
    BYTE PlaceholderReserved[10];
    ULONG ProxiedProcessId;
    ACTIVATION_CONTEXT_STACK _ActivationStack;
    BYTE WorkingOnBehalfTicket[8];
    NTSTATUS ExceptionCode;
    ACTIVATION_CONTEXT_STACK *ActivationContextStackPointer;
    ULONG_PTR InstrumentationCallbackSp;
    ULONG_PTR InstrumentationCallbackPreviousPc;
    ULONG_PTR InstrumentationCallbackPreviousSp;
#ifdef _WIN64
    ULONG TxFsContext;
#endif
    BOOLEAN InstrumentationCallbackDisabled;
#ifdef _WIN64
    BOOLEAN UnalignedLoadStoreExceptions;
#else
    BYTE SpareBytes[23];
    ULONG TxFsContext;
#endif
    GDI_TEB_BATCH GdiTebBatch;
    CLIENT_ID RealClientId;
    HANDLE GdiCachedProcessHandle;
    ULONG GdiClientPID;
    ULONG GdiClientTID;
    PVOID GdiThreadLocalInfo;
    ULONG_PTR Win32ClientInfo[62];
    PVOID glDispatchTable[233];
    ULONG_PTR glReserved1[29];
    PVOID glReserved2;
    PVOID glSectionInfo;
    PVOID glSection;
    PVOID glTable;
    PVOID glCurrentRC;
    PVOID glContext;
    NTSTATUS LastStatusValue;
    UNICODE_STRING StaticUnicodeString;
    WCHAR StaticUnicodeBuffer[261];
    PVOID DeallocationStack;
    PVOID TlsSlots[64];
    LIST_ENTRY(TEB, TlsLinks) TlsLinks;
    PVOID Vdm;
    PVOID ReservedForNtRpc;
    HANDLE DbgSsReserved[2];
    ULONG HardErrorMode;
#ifdef _WIN64
    PVOID Instrumentation[11];
#else
    PVOID Instrumentation[9];
#endif
    GUID ActivityId;
    PVOID SubProcessTag;
    PVOID PerflibData;
    PVOID EtwTraceData;
    PVOID WinSockData;
    ULONG GdiBatchCount;
    union { PROCESSOR_NUMBER CurrentIdealProcessor; ULONG IdealProcessorValue; struct { UCHAR ReservedPad0; UCHAR ReservedPad1; UCHAR ReservedPad2; UCHAR IdealProcessor; }; };
    ULONG GuaranteedStackBytes;
    PVOID ReservedForPerf;
    PVOID ReservedForOle;
    ULONG WaitingOnLoaderLock;
    PVOID SavedPriorityState;
    ULONG_PTR ReservedForCodeCoverage;
    PVOID ThreadPoolData;
    PVOID *TlsExpansionSlots;
#ifdef _WIN64
    PVOID DeallocationBStore;
    PVOID BStoreLimit;
#endif
    ULONG MuiGeneration;
    ULONG IsImpersonating;
    PVOID NlsCache;
    PVOID pShimData;
    ULONG HeapData;
    HANDLE CurrentTransactionHandle;
    TEB_ACTIVE_FRAME *ActiveFrame;
    PVOID FlsData;
    PVOID PreferredLanguages;
    PVOID UserPrefLanguages;
    PVOID MergedPrefLanguages;
    ULONG MuiImpersonation;
    union { USHORT CrossTebFlags; USHORT SpareCrossTebBits : 16; };
    union { USHORT SameTebFlags; struct { USHORT SafeThunkCall : 1; USHORT InDebugPrint : 1; USHORT HasFiberData : 1; USHORT SkipThreadAttach : 1; USHORT WerInShipAssertCode : 1; USHORT RanProcessInit : 1; USHORT ClonedThread : 1; USHORT SuppressDebugMsg : 1; USHORT DisableUserStackWalk : 1; USHORT RtlExceptionAttached : 1; USHORT InitialThread : 1; USHORT SessionAware : 1; USHORT LoadOwner : 1; USHORT LoaderWorker : 1; USHORT SkipLoaderInit : 1; USHORT SpareSameTebBits : 1; }; };
    PVOID TxnScopeEnterCallback;
    PVOID TxnScopeExitCallback;
    PVOID TxnScopeContext;
    ULONG LockCount;
    LONG WowTebOffset;
    PVOID ResourceRetValue;
    PVOID ReservedForWdf;
    ULONGLONG ReservedForCrt;
    GUID EffectiveContainerId;
} TEB;

typedef struct _INITIAL_TEB { struct { PVOID OldStackBase; PVOID OldStackLimit; } OldInitialTeb; PVOID StackBase; PVOID StackLimit; PVOID StackAllocationBase; } INITIAL_TEB;

// Results of NtQueryInformationProcess, NtQuerySystemInformation and friends.
typedef struct _PROCESS_BASIC_INFORMATION { NTSTATUS ExitStatus; PEB *PebBaseAddress; KAFFINITY AffinityMask; KPRIORITY BasePriority; ULONG_PTR UniqueProcessId; ULONG_PTR InheritedFromUniqueProcessId; } PROCESS_BASIC_INFORMATION;
typedef struct _THREAD_BASIC_INFORMATION { NTSTATUS ExitStatus; TEB *TebBaseAddress; CLIENT_ID ClientId; KAFFINITY AffinityMask; KPRIORITY Priority; LONG BasePriority; } THREAD_BASIC_INFORMATION;
typedef struct _SYSTEM_BASIC_INFORMATION { ULONG Reserved; ULONG TimerResolution; ULONG PageSize; ULONG NumberOfPhysicalPages; ULONG LowestPhysicalPageNumber; ULONG HighestPhysicalPageNumber; ULONG AllocationGranularity; PVOID MinimumUserModeAddress; PVOID MaximumUserModeAddress; KAFFINITY ActiveProcessorsAffinityMask; UCHAR NumberOfProcessors; } SYSTEM_BASIC_INFORMATION;
typedef enum _KTHREAD_STATE { Initialized, Ready, Running, Standby, Terminated, Waiting, Transition, DeferredReady, GateWaitObsolete, WaitingForProcessInSwap } KTHREAD_STATE;
typedef enum _KWAIT_REASON { Executive, FreePage, PageIn, PoolAllocation, DelayExecution, Suspended, UserRequest, WrExecutive, WrFreePage, WrPageIn, WrPoolAllocation, WrDelayExecution, WrSuspended, WrUserRequest, WrEventPair, WrQueue, WrLpcReceive, WrLpcReply, WrVirtualMemory, WrPageOut, WrRendezvous, WrKeyedEvent, WrTerminated, WrProcessInSwap, WrCpuRateControl, WrCalloutStack, WrKernel, WrResource, WrPushLock, WrMutex, WrQuantumEnd, WrDispatchInt, WrPreempted, WrYieldExecution, WrFastMutex, WrGuardedMutex, WrRundown, WrAlertByThreadId, WrDeferredPreempt, WrPhysicalFault, WrIoRing, WrMdlCache, WrRcu } KWAIT_REASON;
typedef struct _SYSTEM_THREAD_INFORMATION { LARGE_INTEGER KernelTime; LARGE_INTEGER UserTime; filetime_t CreateTime; ULONG WaitTime; PVOID StartAddress; CLIENT_ID ClientId; KPRIORITY Priority; LONG BasePriority; ULONG ContextSwitches; KTHREAD_STATE ThreadState; KWAIT_REASON WaitReason; } SYSTEM_THREAD_INFORMATION;
typedef struct _SYSTEM_PROCESS_INFORMATION {
    OFFSET(SYSTEM_PROCESS_INFORMATION) NextEntryOffset;
    ULONG NumberOfThreads;
    LARGE_INTEGER WorkingSetPrivateSize;
    ULONG HardFaultCount;
    ULONG NumberOfThreadsHighWatermark;
    ULONGLONG CycleTime;
    filetime_t CreateTime;
    LARGE_INTEGER UserTime;
    LARGE_INTEGER KernelTime;
    UNICODE_STRING ImageName;
    KPRIORITY BasePriority;
    HANDLE UniqueProcessId;
    HANDLE InheritedFromUniqueProcessId;
    ULONG HandleCount;
    ULONG SessionId;
    ULONG_PTR UniqueProcessKey;
    SIZE_T PeakVirtualSize;
    SIZE_T VirtualSize;
    ULONG PageFaultCount;
    SIZE_T PeakWorkingSetSize;
    SIZE_T WorkingSetSize;
    SIZE_T QuotaPeakPagedPoolUsage;
    SIZE_T QuotaPagedPoolUsage;
    SIZE_T QuotaPeakNonPagedPoolUsage;
    SIZE_T QuotaNonPagedPoolUsage;
    SIZE_T PagefileUsage;
    SIZE_T PeakPagefileUsage;
    SIZE_T PrivatePageCount;
    LARGE_INTEGER ReadOperationCount;
    LARGE_INTEGER WriteOperationCount;
    LARGE_INTEGER OtherOperationCount;
    LARGE_INTEGER ReadTransferCount;
    LARGE_INTEGER WriteTransferCount;
    LARGE_INTEGER OtherTransferCount;
    SYSTEM_THREAD_INFORMATION Threads[1];
} SYSTEM_PROCESS_INFORMATION;
typedef struct _SYSTEM_HANDLE_TABLE_ENTRY_INFO { USHORT UniqueProcessId; USHORT CreatorBackTraceIndex; UCHAR ObjectTypeIndex; UCHAR HandleAttributes; USHORT HandleValue; PVOID Object; ACCESS_MASK GrantedAccess; } SYSTEM_HANDLE_TABLE_ENTRY_INFO;
typedef struct _SYSTEM_HANDLE_INFORMATION { ULONG NumberOfHandles; SYSTEM_HANDLE_TABLE_ENTRY_INFO Handles[1]; } SYSTEM_HANDLE_INFORMATION;
typedef struct _SYSTEM_HANDLE_TABLE_ENTRY_INFO_EX { PVOID Object; ULONG_PTR UniqueProcessId; ULONG_PTR HandleValue; ACCESS_MASK GrantedAccess; USHORT CreatorBackTraceIndex; USHORT ObjectTypeIndex; ULONG HandleAttributes; ULONG Reserved; } SYSTEM_HANDLE_TABLE_ENTRY_INFO_EX;
typedef struct _SYSTEM_HANDLE_INFORMATION_EX { ULONG_PTR NumberOfHandles; ULONG_PTR Reserved; SYSTEM_HANDLE_TABLE_ENTRY_INFO_EX Handles[1]; } SYSTEM_HANDLE_INFORMATION_EX;
typedef struct _RTL_PROCESS_MODULE_INFORMATION { HANDLE Section; PVOID MappedBase; PVOID ImageBase; ULONG ImageSize; hex32 Flags; USHORT LoadOrderIndex; USHORT InitOrderIndex; USHORT LoadCount; USHORT OffsetToFileName; CHAR FullPathName[256]; } RTL_PROCESS_MODULE_INFORMATION;
typedef struct _RTL_PROCESS_MODULES { ULONG NumberOfModules; RTL_PROCESS_MODULE_INFORMATION Modules[1]; } RTL_PROCESS_MODULES;
typedef struct _SYSTEM_KERNEL_DEBUGGER_INFORMATION { BOOLEAN KernelDebuggerEnabled; BOOLEAN KernelDebuggerNotPresent; } SYSTEM_KERNEL_DEBUGGER_INFORMATION;
typedef struct _SYSTEM_CODEINTEGRITY_INFORMATION { ULONG Length; hex32 CodeIntegrityOptions; } SYSTEM_CODEINTEGRITY_INFORMATION;
typedef struct _SYSTEM_TIMEOFDAY_INFORMATION { filetime_t BootTime; filetime_t CurrentTime; LARGE_INTEGER TimeZoneBias; ULONG TimeZoneId; ULONG Reserved; ULONGLONG BootTimeBias; ULONGLONG SleepTimeBias; } SYSTEM_TIMEOFDAY_INFORMATION;
typedef struct _SECTION_IMAGE_INFORMATION {
    PVOID TransferAddress; ULONG ZeroBits; SIZE_T MaximumStackSize; SIZE_T CommittedStackSize; ULONG SubSystemType;
    union { struct { USHORT SubSystemMinorVersion; USHORT SubSystemMajorVersion; }; ULONG SubSystemVersion; };
    union { struct { USHORT MajorOperatingSystemVersion; USHORT MinorOperatingSystemVersion; }; ULONG OperatingSystemVersion; };
    IMAGE_FILE_FLAGS ImageCharacteristics; IMAGE_DLL_FLAGS DllCharacteristics; IMAGE_FILE_MACHINE Machine; BOOLEAN ImageContainsCode;
    union { UCHAR ImageFlags; struct { UCHAR ComPlusNativeReady : 1; UCHAR ComPlusILOnly : 1; UCHAR ImageDynamicallyRelocated : 1; UCHAR ImageMappedFlat : 1; UCHAR BaseBelow4gb : 1; UCHAR ComPlusPrefer32bit : 1; UCHAR Reserved : 2; }; };
    ULONG LoaderFlags; ULONG ImageFileSize; hex32 CheckSum;
} SECTION_IMAGE_INFORMATION;
typedef struct _RTL_USER_PROCESS_INFORMATION { ULONG Length; HANDLE ProcessHandle; HANDLE ThreadHandle; CLIENT_ID ClientId; SECTION_IMAGE_INFORMATION ImageInformation; } RTL_USER_PROCESS_INFORMATION;
typedef struct _PS_ATTRIBUTE { ULONG_PTR Attribute; SIZE_T Size; union { ULONG_PTR Value; PVOID ValuePtr; }; SIZE_T *ReturnLength; } PS_ATTRIBUTE;
typedef struct _PS_ATTRIBUTE_LIST { SIZE_T TotalLength; PS_ATTRIBUTE Attributes[1]; } PS_ATTRIBUTE_LIST;
typedef struct _PS_PROTECTION { union { UCHAR Level; struct { UCHAR Type : 3; UCHAR Audit : 1; UCHAR Signer : 4; }; }; } PS_PROTECTION;
typedef struct _OBJECT_DIRECTORY_INFORMATION { UNICODE_STRING Name; UNICODE_STRING TypeName; } OBJECT_DIRECTORY_INFORMATION;
typedef struct _LDR_DLL_LOADED_NOTIFICATION_DATA { ULONG Flags; UNICODE_STRING *FullDllName; UNICODE_STRING *BaseDllName; PVOID DllBase; ULONG SizeOfImage; } LDR_DLL_LOADED_NOTIFICATION_DATA;
typedef LDR_DLL_LOADED_NOTIFICATION_DATA LDR_DLL_UNLOADED_NOTIFICATION_DATA;
typedef struct _PORT_MESSAGE {
    union { struct { SHORT DataLength; SHORT TotalLength; } s1; ULONG Length; } u1;
    union { struct { SHORT Type; SHORT DataInfoOffset; } s2; ULONG ZeroInit; } u2;
    union { CLIENT_ID ClientId; double DoNotUseThisField; };
    ULONG MessageId;
    union { ULONG_PTR ClientViewSize; ULONG CallbackId; };
} PORT_MESSAGE;

#ifdef _WIN64
// The NT heap (not the segment heap). Entries are encoded with HEAP.Encoding.
enum __bitmask HEAP_ENTRY_FLAGS : UCHAR { HEAP_ENTRY_BUSY = 1, HEAP_ENTRY_EXTRA_PRESENT = 2, HEAP_ENTRY_FILL_PATTERN = 4, HEAP_ENTRY_VIRTUAL_ALLOC = 8, HEAP_ENTRY_LAST_ENTRY = 0x10 };
enum __bitmask HEAP_FLAGS : ULONG { HEAP_NO_SERIALIZE = 1, HEAP_GROWABLE = 2, HEAP_GENERATE_EXCEPTIONS = 4, HEAP_ZERO_MEMORY = 8, HEAP_REALLOC_IN_PLACE_ONLY = 0x10, HEAP_TAIL_CHECKING_ENABLED = 0x20, HEAP_FREE_CHECKING_ENABLED = 0x40, HEAP_DISABLE_COALESCE_ON_FREE = 0x80, HEAP_CREATE_ENABLE_EXECUTE = 0x40000, HEAP_SKIP_VALIDATION_CHECKS = 0x10000000, HEAP_VALIDATE_ALL_ENABLED = 0x20000000, HEAP_VALIDATE_PARAMETERS_ENABLED = 0x40000000 };
typedef struct _HEAP_ENTRY { union { struct { PVOID PreviousBlockPrivateData; union { struct { USHORT Size; HEAP_ENTRY_FLAGS Flags; UCHAR SmallTagIndex; }; ULONG SubSegmentCode; }; USHORT PreviousSize; union { UCHAR SegmentOffset; UCHAR LFHFlags; }; UCHAR UnusedBytes; }; struct { PVOID ReservedForAlignment; hex64 AgregateCode; }; }; } HEAP_ENTRY;
typedef struct _HEAP_FREE_ENTRY { HEAP_ENTRY HeapEntry; LIST_ENTRY(HEAP_FREE_ENTRY, FreeList) FreeList; } HEAP_FREE_ENTRY;
typedef struct _HEAP_SEGMENT { HEAP_ENTRY Entry; hex32 SegmentSignature; hex32 SegmentFlags; LIST_ENTRY(HEAP_SEGMENT, SegmentListEntry) SegmentListEntry; struct _HEAP *Heap; PVOID BaseAddress; ULONG NumberOfPages; HEAP_ENTRY *FirstEntry; HEAP_ENTRY *LastValidEntry; ULONG NumberOfUnCommittedPages; ULONG NumberOfUnCommittedRanges; USHORT SegmentAllocatorBackTraceIndex; USHORT Reserved; LIST_ENTRY UCRSegmentList; } HEAP_SEGMENT;
typedef struct _HEAP_COUNTERS { ULONG_PTR TotalMemoryReserved; ULONG_PTR TotalMemoryCommitted; ULONG_PTR TotalMemoryLargeUCR; ULONG_PTR TotalSizeInVirtualBlocks; ULONG TotalSegments; ULONG TotalUCRs; ULONG CommittOps; ULONG DeCommitOps; ULONG LockAcquires; ULONG LockCollisions; ULONG CommitRate; ULONG DecommittRate; ULONG CommitFailures; ULONG InBlockCommitFailures; ULONG PollIntervalCounter; ULONG DecommitsSinceLastCheck; ULONG HeapPollInterval; ULONG AllocAndFreeOps; ULONG AllocationIndicesActive; ULONG InBlockDeccommits; ULONG_PTR InBlockDeccomitSize; ULONG_PTR HighWatermarkSize; ULONG_PTR LastPolledSize; } HEAP_COUNTERS;
typedef struct _HEAP_TUNING_PARAMETERS { ULONG CommittThresholdShift; ULONG_PTR MaxPreCommittThreshold; } HEAP_TUNING_PARAMETERS;
typedef struct _RTL_HEAP_MEMORY_LIMIT_DATA { ULONG_PTR CommitLimitBytes; ULONG_PTR CommitLimitFailureCode; ULONG_PTR MaxAllocationSizeBytes; ULONG_PTR AllocationLimitFailureCode; } RTL_HEAP_MEMORY_LIMIT_DATA;
typedef struct _HEAP {
    HEAP_SEGMENT Segment;
    HEAP_FLAGS Flags;
    HEAP_FLAGS ForceFlags;
    ULONG CompatibilityFlags;
    hex32 EncodeFlagMask;
    HEAP_ENTRY Encoding;
    ULONG Interceptor;
    ULONG VirtualMemoryThreshold;
    hex32 Signature;
    ULONG_PTR SegmentReserve;
    ULONG_PTR SegmentCommit;
    ULONG_PTR DeCommitFreeBlockThreshold;
    ULONG_PTR DeCommitTotalFreeThreshold;
    ULONG_PTR TotalFreeSize;
    ULONG_PTR MaximumAllocationSize;
    USHORT ProcessHeapsListIndex;
    USHORT HeaderValidateLength;
    PVOID HeaderValidateCopy;
    USHORT NextAvailableTagIndex;
    USHORT MaximumTagIndex;
    PVOID TagEntries;
    LIST_ENTRY UCRList;
    ULONG_PTR AlignRound;
    ULONG_PTR AlignMask;
    LIST_ENTRY VirtualAllocdBlocks;
    LIST_ENTRY(HEAP_SEGMENT, SegmentListEntry) SegmentList;
    USHORT AllocatorBackTraceIndex;
    ULONG NonDedicatedListLength;
    PVOID BlocksIndex;
    PVOID UCRIndex;
    PVOID PseudoTagEntries;
    LIST_ENTRY(HEAP_FREE_ENTRY, FreeList) FreeLists;
    PVOID LockVariable;
    int (*CommitRoutine)(void);
    RTL_RUN_ONCE StackTraceInitVar;
    RTL_HEAP_MEMORY_LIMIT_DATA CommitLimitData;
    PVOID FrontEndHeap;
    USHORT FrontHeapLockCount;
    UCHAR FrontEndHeapType;
    UCHAR RequestedFrontEndHeapType;
    PWSTR FrontEndHeapUsageData;
    USHORT FrontEndHeapMaximumIndex;
    UCHAR FrontEndHeapStatusBitmap[129];
    HEAP_COUNTERS Counters;
    HEAP_TUNING_PARAMETERS TuningParameters;
} HEAP;

// Kernel side, x64.
typedef struct _KLDR_DATA_TABLE_ENTRY { LIST_ENTRY(KLDR_DATA_TABLE_ENTRY, InLoadOrderLinks) InLoadOrderLinks; PVOID ExceptionTable; ULONG ExceptionTableSize; PVOID GpValue; PVOID NonPagedDebugInfo; PVOID DllBase; PVOID EntryPoint; ULONG SizeOfImage; UNICODE_STRING FullDllName; UNICODE_STRING BaseDllName; hex32 Flags; USHORT LoadCount; union { struct { USHORT SignatureLevel : 4; USHORT SignatureType : 3; USHORT Unused : 9; }; USHORT EntireField; } u1; PVOID SectionPointer; hex32 CheckSum; ULONG CoverageSectionSize; PVOID CoverageSection; PVOID LoadedImports; PVOID Spare; ULONG SizeOfImageNotRounded; time32_t TimeDateStamp; } KLDR_DATA_TABLE_ENTRY;
typedef union _KGDTENTRY64 { struct { USHORT LimitLow; USHORT BaseLow; union { struct { UCHAR BaseMiddle; UCHAR Flags1; UCHAR Flags2; UCHAR BaseHigh; } Bytes; struct { ULONG BaseMiddle : 8; ULONG Type : 5; ULONG Dpl : 2; ULONG Present : 1; ULONG LimitHigh : 4; ULONG System : 1; ULONG LongMode : 1; ULONG DefaultBig : 1; ULONG Granularity : 1; ULONG BaseHigh : 8; } Bits; }; ULONG BaseUpper; ULONG MustBeZero; }; struct { LONG64 DataLow; LONG64 DataHigh; }; } KGDTENTRY64;
typedef union _KIDTENTRY64 { struct { USHORT OffsetLow; USHORT Selector; USHORT IstIndex : 3; USHORT Reserved0 : 5; USHORT Type : 5; USHORT Dpl : 2; USHORT Present : 1; USHORT OffsetMiddle; ULONG OffsetHigh; ULONG Reserved1; }; hex64 Alignment; } KIDTENTRY64;
#pragma pack(push, 4)
typedef struct _KTSS64 { ULONG Reserved0; hex64 Rsp0; hex64 Rsp1; hex64 Rsp2; hex64 Ist[8]; ULONG64 Reserved1; USHORT Reserved2; USHORT IoMapBase; } KTSS64;
#pragma pack(pop)
typedef struct _POOL_HEADER { union { struct { USHORT PreviousSize : 8; USHORT PoolIndex : 8; USHORT BlockSize : 8; USHORT PoolType : 8; }; ULONG Ulong1; }; char PoolTag[4]; union { PVOID ProcessBilled; struct { USHORT AllocatorBackTraceIndex; USHORT PoolTagHash; }; }; } POOL_HEADER;
#endif

// Registry hive files.
#pragma pack(push, 4)
enum __bitmask KEY_NODE_FLAGS : USHORT { KEY_VOLATILE = 1, KEY_HIVE_EXIT = 2, KEY_HIVE_ENTRY = 4, KEY_NO_DELETE = 8, KEY_SYM_LINK = 0x10, KEY_COMP_NAME = 0x20, KEY_PREDEF_HANDLE = 0x40, KEY_VIRT_MIRRORED = 0x80, KEY_VIRT_TARGET = 0x100, KEY_VIRTUAL_STORE = 0x200 };
typedef struct _CHILD_LIST { ULONG Count; hex32 List; } CHILD_LIST;
typedef struct _HBASE_BLOCK { char Signature[4]; ULONG Sequence1; ULONG Sequence2; filetime_t TimeStamp; ULONG Major; ULONG Minor; ULONG Type; ULONG Format; hex32 RootCell; ULONG Length; ULONG Cluster; WCHAR FileName[32]; GUID RmId; GUID LogId; ULONG Flags; GUID TmId; char GuidSignature[4]; filetime_t LastReorganizeTime; ULONG Reserved1[83]; hex32 CheckSum; ULONG Reserved2[882]; GUID ThawTmId; GUID ThawRmId; GUID ThawLogId; ULONG BootType; ULONG BootRecover; } HBASE_BLOCK;
typedef struct _HBIN { char Signature[4]; hex32 FileOffset; ULONG Size; ULONG Reserved1[2]; filetime_t TimeStamp; ULONG Spare; } HBIN;
typedef struct _CM_KEY_NODE { char Signature[2]; KEY_NODE_FLAGS Flags; filetime_t LastWriteTime; UCHAR AccessBits; UCHAR LayerSemantics : 2; UCHAR Spare1 : 5; UCHAR InheritClass : 1; USHORT Spare2; hex32 Parent; ULONG SubKeyCounts[2]; hex32 SubKeyLists[2]; CHILD_LIST ValueList; hex32 Security; hex32 Class; ULONG MaxNameLen : 16; ULONG UserFlags : 4; ULONG VirtControlFlags : 4; ULONG Debug : 8; ULONG MaxClassLen; ULONG MaxValueNameLen; ULONG MaxValueDataLen; ULONG WorkVar; USHORT NameLength; USHORT ClassLength; char Name[]; } CM_KEY_NODE;
typedef struct _CM_KEY_VALUE { char Signature[2]; USHORT NameLength; ULONG DataLength; hex32 Data; REG_TYPE Type; USHORT Flags; USHORT Spare; char Name[]; } CM_KEY_VALUE;
#pragma pack(pop)
