// What the MSVC compiler and its library put in binaries.

// RTTI. On x64 the references are image-relative; on x86 they are pointers.
typedef struct TypeDescriptor { PVOID *pVFTable; PVOID spare; char name[]; } TypeDescriptor;
typedef struct PMD { int mdisp; int pdisp; int vdisp; } PMD;
enum __bitmask RTTI_BASE_FLAGS : DWORD { BCD_NOTVISIBLE = 1, BCD_AMBIGUOUS = 2, BCD_PRIVORPROTBASE = 4, BCD_PRIVORPROTINCOMPOBJ = 8, BCD_VBOFCONTOBJ = 0x10, BCD_NONPOLYMORPHIC = 0x20, BCD_HASPCHD = 0x40 };
enum __bitmask RTTI_CLASS_FLAGS : DWORD { CHD_MULTINH = 1, CHD_VIRTINH = 2, CHD_AMBIGUOUS = 4 };
#ifdef _WIN64
typedef struct RTTICompleteObjectLocator { DWORD signature; DWORD offset; DWORD cdOffset; RVA(TypeDescriptor) pTypeDescriptor; RVA(RTTIClassHierarchyDescriptor) pClassDescriptor; RVA(RTTICompleteObjectLocator) pSelf; } RTTICompleteObjectLocator;
typedef struct RTTIClassHierarchyDescriptor { DWORD signature; RTTI_CLASS_FLAGS attributes; DWORD numBaseClasses; RVA(RVA(RTTIBaseClassDescriptor)[numBaseClasses]) pBaseClassArray; } RTTIClassHierarchyDescriptor;
typedef struct RTTIBaseClassDescriptor { RVA(TypeDescriptor) pTypeDescriptor; DWORD numContainedBases; PMD where; RTTI_BASE_FLAGS attributes; RVA(RTTIClassHierarchyDescriptor) pClassDescriptor; } RTTIBaseClassDescriptor;
typedef struct RTTIBaseClassArray { RVA(RTTIBaseClassDescriptor) arrayOfBaseClassDescriptors[]; } RTTIBaseClassArray;
#else
typedef struct RTTICompleteObjectLocator { DWORD signature; DWORD offset; DWORD cdOffset; struct TypeDescriptor *pTypeDescriptor; struct RTTIClassHierarchyDescriptor *pClassDescriptor; } RTTICompleteObjectLocator;
typedef struct RTTIClassHierarchyDescriptor { DWORD signature; RTTI_CLASS_FLAGS attributes; DWORD numBaseClasses; struct RTTIBaseClassDescriptor *(*pBaseClassArray)[numBaseClasses]; } RTTIClassHierarchyDescriptor;
typedef struct RTTIBaseClassDescriptor { struct TypeDescriptor *pTypeDescriptor; DWORD numContainedBases; PMD where; RTTI_BASE_FLAGS attributes; struct RTTIClassHierarchyDescriptor *pClassDescriptor; } RTTIBaseClassDescriptor;
typedef struct RTTIBaseClassArray { struct RTTIBaseClassDescriptor *arrayOfBaseClassDescriptors[]; } RTTIBaseClassArray;
#endif

// C++ exceptions, as read by __CxxFrameHandler3.
enum CXX_FRAME_MAGIC : DWORD { EH_MAGIC_NUMBER1 = 0x19930520, EH_MAGIC_NUMBER2 = 0x19930521, EH_MAGIC_NUMBER3 = 0x19930522 };
enum __bitmask CXX_HANDLER_FLAGS : DWORD { HT_IsConst = 1, HT_IsVolatile = 2, HT_IsUnaligned = 4, HT_IsReference = 8, HT_IsResumable = 0x10, HT_IsStdDotDot = 0x40, HT_IsComplusEh = 0x80000000 };
enum __bitmask CXX_CATCHABLE_FLAGS : DWORD { CT_IsSimpleType = 1, CT_ByReferenceOnly = 2, CT_HasVirtualBase = 4, CT_IsWinRTHandle = 8, CT_IsStdBadAlloc = 0x10 };
enum __bitmask CXX_THROW_FLAGS : DWORD { TI_IsConst = 1, TI_IsVolatile = 2, TI_IsUnaligned = 4, TI_IsPure = 8, TI_IsWinRT = 0x10 };
#ifdef _WIN64
typedef struct UnwindMapEntry { int toState; RVA(void()) action; } UnwindMapEntry;
typedef struct TryBlockMapEntry { int tryLow; int tryHigh; int catchHigh; int nCatches; RVA(HandlerType[nCatches]) pHandlerArray; } TryBlockMapEntry;
typedef struct HandlerType { CXX_HANDLER_FLAGS adjectives; RVA(TypeDescriptor) pType; int dispCatchObj; RVA(void()) pAddressOfHandler; int dispFrame; } HandlerType;
typedef struct IpToStateMapEntry { RVA(void) Ip; int State; } IpToStateMapEntry;
typedef struct FuncInfo { CXX_FRAME_MAGIC magicNumber : 29; DWORD bbtFlags : 3; int maxState; RVA(UnwindMapEntry[maxState]) pUnwindMap; DWORD nTryBlocks; RVA(TryBlockMapEntry[nTryBlocks]) pTryBlockMap; DWORD nIPMapEntries; RVA(IpToStateMapEntry[nIPMapEntries]) pIPtoStateMap; int dispUnwindHelp; RVA pESTypeList; hex32 EHFlags; } FuncInfo;
typedef struct ThrowInfo { CXX_THROW_FLAGS attributes; RVA(void()) pmfnUnwind; RVA(void()) pForwardCompat; RVA(CatchableTypeArray) pCatchableTypeArray; } ThrowInfo;
typedef struct CatchableType { CXX_CATCHABLE_FLAGS properties; RVA(TypeDescriptor) pType; PMD thisDisplacement; int sizeOrOffset; RVA(void()) copyFunction; } CatchableType;
typedef struct CatchableTypeArray { int nCatchableTypes; RVA(CatchableType) arrayOfCatchableTypes[]; } CatchableTypeArray;
#else
typedef struct UnwindMapEntry { int toState; void (*action)(void); } UnwindMapEntry;
typedef struct TryBlockMapEntry { int tryLow; int tryHigh; int catchHigh; int nCatches; struct HandlerType (*pHandlerArray)[nCatches]; } TryBlockMapEntry;
typedef struct HandlerType { CXX_HANDLER_FLAGS adjectives; struct TypeDescriptor *pType; int dispCatchObj; void (*addressOfHandler)(void); } HandlerType;
typedef struct FuncInfo { CXX_FRAME_MAGIC magicNumber : 29; DWORD bbtFlags : 3; int maxState; UnwindMapEntry (*pUnwindMap)[maxState]; DWORD nTryBlocks; TryBlockMapEntry (*pTryBlockMap)[nTryBlocks]; DWORD nIPMapEntries; void *pIPtoStateMap; void *pESTypeList; hex32 EHFlags; } FuncInfo;
typedef struct ThrowInfo { CXX_THROW_FLAGS attributes; void (*pmfnUnwind)(void); int (*pForwardCompat)(void); struct CatchableTypeArray *pCatchableTypeArray; } ThrowInfo;
typedef struct CatchableType { CXX_CATCHABLE_FLAGS properties; struct TypeDescriptor *pType; PMD thisDisplacement; int sizeOrOffset; void (*copyFunction)(void); } CatchableType;
typedef struct CatchableTypeArray { int nCatchableTypes; struct CatchableType *arrayOfCatchableTypes[]; } CatchableTypeArray;
#endif
// The table behind __except and __finally on x64 (__C_specific_handler).
typedef struct SCOPE_TABLE_ENTRY { RVA BeginAddress; RVA EndAddress; RVA(void()) HandlerAddress; RVA JumpTarget; } SCOPE_TABLE_ENTRY;
typedef struct SCOPE_TABLE { DWORD Count; SCOPE_TABLE_ENTRY ScopeRecord[]; } SCOPE_TABLE;
#ifndef _WIN64
// _except_handler4 frames.
typedef struct EH4_SCOPETABLE_RECORD { DWORD EnclosingLevel; int (*FilterFunc)(void); void (*HandlerFunc)(void); } EH4_SCOPETABLE_RECORD;
typedef struct EH4_SCOPETABLE { int GSCookieOffset; int GSCookieXOROffset; int EHCookieOffset; int EHCookieXOROffset; EH4_SCOPETABLE_RECORD ScopeRecord[]; } EH4_SCOPETABLE;
typedef struct EH3_EXCEPTION_REGISTRATION { struct EH3_EXCEPTION_REGISTRATION *Next; void (*ExceptionHandler)(void); EH4_SCOPETABLE *ScopeTable; DWORD TryLevel; } EH3_EXCEPTION_REGISTRATION;
#endif

// Library containers as release builds lay them out (_ITERATOR_DEBUG_LEVEL 0).
struct std::string { union { char _Buf[16]; char *_Ptr; }; size_t _Mysize; size_t _Myres; };
struct std::wstring { union { WCHAR _Buf[8]; WCHAR *_Ptr; }; size_t _Mysize; size_t _Myres; };
struct std::string_view { const char *_Mydata; size_t _Mysize; };
struct std::wstring_view { const WCHAR *_Mydata; size_t _Mysize; };
struct std::vector { void *_Myfirst; void *_Mylast; void *_Myend; };
struct std::_Ref_count_base { PVOID *__vfptr; LONG _Uses; LONG _Weaks; };
struct std::shared_ptr { void *_Ptr; std::_Ref_count_base *_Rep; };
struct std::weak_ptr { void *_Ptr; std::_Ref_count_base *_Rep; };
struct std::unique_ptr { void *_Myptr; };
struct std::list { void *_Myhead; size_t _Mysize; };
struct std::map { void *_Myhead; size_t _Mysize; };
struct std::set { void *_Myhead; size_t _Mysize; };
struct std::unordered_map { float _Max_bucket_size; void *_List_head; size_t _List_size; void *_Vec_first; void *_Vec_last; void *_Vec_end; size_t _Mask; size_t _Maxidx; };
struct std::deque { void *_Myproxy; void **_Map; size_t _Mapsize; size_t _Myoff; size_t _Mysize; };
struct std::exception { PVOID *__vfptr; const char *_What; bool _DoFree; };
struct std::type_info { PVOID *__vfptr; char *_UndecoratedName; char _DecoratedName[]; };
// The names IDA uses.
typedef RTTICompleteObjectLocator _s_RTTICompleteObjectLocator;
typedef RTTIClassHierarchyDescriptor _s_RTTIClassHierarchyDescriptor;
typedef RTTIBaseClassDescriptor _s_RTTIBaseClassDescriptor;
typedef RTTIBaseClassArray _s_RTTIBaseClassArray;
typedef FuncInfo _s_FuncInfo;
typedef TryBlockMapEntry _s_TryBlockMapEntry;
typedef HandlerType _s_HandlerType;
typedef UnwindMapEntry _s_UnwindMapEntry;
typedef ThrowInfo _s_ThrowInfo;
typedef CatchableType _s_CatchableType;
typedef CatchableTypeArray _s_CatchableTypeArray;
