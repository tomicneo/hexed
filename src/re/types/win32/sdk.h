// Condensed from the headers of Windows SDK 10.0.28000. Fields that hold flags, dates, addresses and codes have types that say so.
#pragma pack(push, 2)
struct IMAGE_DOS_HEADER { char e_magic[2]; WORD e_cblp; WORD e_cp; WORD e_crlc; WORD e_cparhdr; WORD e_minalloc; WORD e_maxalloc; WORD e_ss; WORD e_sp; WORD e_csum; WORD e_ip; WORD e_cs; WORD e_lfarlc; WORD e_ovno; WORD e_res[4]; WORD e_oemid; WORD e_oeminfo; WORD e_res2[10]; OFFSET(IMAGE_NT_HEADERS) e_lfanew; };
#pragma pack(pop)
struct IMAGE_FILE_HEADER { IMAGE_FILE_MACHINE Machine; WORD NumberOfSections; time32_t TimeDateStamp; FILEOFFSET(IMAGE_SYMBOL[NumberOfSymbols]) PointerToSymbolTable; DWORD NumberOfSymbols; WORD SizeOfOptionalHeader; IMAGE_FILE_FLAGS Characteristics; };
struct IMAGE_DATA_DIRECTORY { RVA VirtualAddress; DWORD Size; };
struct IMAGE_OPTIONAL_HEADER32 { IMAGE_OPTIONAL_MAGIC Magic; BYTE MajorLinkerVersion; BYTE MinorLinkerVersion; DWORD SizeOfCode; DWORD SizeOfInitializedData; DWORD SizeOfUninitializedData; RVA(void()) AddressOfEntryPoint; RVA BaseOfCode; RVA BaseOfData; hex32 ImageBase; DWORD SectionAlignment; DWORD FileAlignment; WORD MajorOperatingSystemVersion; WORD MinorOperatingSystemVersion; WORD MajorImageVersion; WORD MinorImageVersion; WORD MajorSubsystemVersion; WORD MinorSubsystemVersion; DWORD Win32VersionValue; DWORD SizeOfImage; DWORD SizeOfHeaders; hex32 CheckSum; IMAGE_SUBSYSTEM Subsystem; IMAGE_DLL_FLAGS DllCharacteristics; DWORD SizeOfStackReserve; DWORD SizeOfStackCommit; DWORD SizeOfHeapReserve; DWORD SizeOfHeapCommit; DWORD LoaderFlags; DWORD NumberOfRvaAndSizes; IMAGE_DATA_DIRECTORY DataDirectory[16]; };
#pragma pack(push, 4)
struct IMAGE_OPTIONAL_HEADER64 { IMAGE_OPTIONAL_MAGIC Magic; BYTE MajorLinkerVersion; BYTE MinorLinkerVersion; DWORD SizeOfCode; DWORD SizeOfInitializedData; DWORD SizeOfUninitializedData; RVA(void()) AddressOfEntryPoint; RVA BaseOfCode; hex64 ImageBase; DWORD SectionAlignment; DWORD FileAlignment; WORD MajorOperatingSystemVersion; WORD MinorOperatingSystemVersion; WORD MajorImageVersion; WORD MinorImageVersion; WORD MajorSubsystemVersion; WORD MinorSubsystemVersion; DWORD Win32VersionValue; DWORD SizeOfImage; DWORD SizeOfHeaders; hex32 CheckSum; IMAGE_SUBSYSTEM Subsystem; IMAGE_DLL_FLAGS DllCharacteristics; ULONGLONG SizeOfStackReserve; ULONGLONG SizeOfStackCommit; ULONGLONG SizeOfHeapReserve; ULONGLONG SizeOfHeapCommit; DWORD LoaderFlags; DWORD NumberOfRvaAndSizes; IMAGE_DATA_DIRECTORY DataDirectory[16]; };
#pragma pack(pop)
struct IMAGE_ROM_OPTIONAL_HEADER { WORD Magic; BYTE MajorLinkerVersion; BYTE MinorLinkerVersion; DWORD SizeOfCode; DWORD SizeOfInitializedData; DWORD SizeOfUninitializedData; DWORD AddressOfEntryPoint; DWORD BaseOfCode; DWORD BaseOfData; DWORD BaseOfBss; DWORD GprMask; DWORD CprMask[4]; DWORD GpValue; };
struct IMAGE_NT_HEADERS32 { char Signature[4]; IMAGE_FILE_HEADER FileHeader; IMAGE_OPTIONAL_HEADER32 OptionalHeader; };
struct IMAGE_NT_HEADERS64 { char Signature[4]; IMAGE_FILE_HEADER FileHeader; IMAGE_OPTIONAL_HEADER64 OptionalHeader; };
struct IMAGE_ROM_HEADERS { IMAGE_FILE_HEADER FileHeader; IMAGE_ROM_OPTIONAL_HEADER OptionalHeader; };
#pragma pack(push, 2)
struct IMAGE_OS2_HEADER { WORD ne_magic; CHAR ne_ver; CHAR ne_rev; WORD ne_enttab; WORD ne_cbenttab; LONG ne_crc; WORD ne_flags; WORD ne_autodata; WORD ne_heap; WORD ne_stack; LONG ne_csip; LONG ne_sssp; WORD ne_cseg; WORD ne_cmod; WORD ne_cbnrestab; WORD ne_segtab; WORD ne_rsrctab; WORD ne_restab; WORD ne_modtab; WORD ne_imptab; LONG ne_nrestab; WORD ne_cmovent; WORD ne_align; WORD ne_cres; BYTE ne_exetyp; BYTE ne_flagsothers; WORD ne_pretthunks; WORD ne_psegrefbytes; WORD ne_swaparea; WORD ne_expver; };
#pragma pack(pop)
#pragma pack(push, 2)
struct IMAGE_VXD_HEADER { WORD e32_magic; BYTE e32_border; BYTE e32_worder; DWORD e32_level; WORD e32_cpu; WORD e32_os; DWORD e32_ver; DWORD e32_mflags; DWORD e32_mpages; DWORD e32_startobj; DWORD e32_eip; DWORD e32_stackobj; DWORD e32_esp; DWORD e32_pagesize; DWORD e32_lastpagesize; DWORD e32_fixupsize; DWORD e32_fixupsum; DWORD e32_ldrsize; DWORD e32_ldrsum; DWORD e32_objtab; DWORD e32_objcnt; DWORD e32_objmap; DWORD e32_itermap; DWORD e32_rsrctab; DWORD e32_rsrccnt; DWORD e32_restab; DWORD e32_enttab; DWORD e32_dirtab; DWORD e32_dircnt; DWORD e32_fpagetab; DWORD e32_frectab; DWORD e32_impmod; DWORD e32_impmodcnt; DWORD e32_impproc; DWORD e32_pagesum; DWORD e32_datapage; DWORD e32_preload; DWORD e32_nrestab; DWORD e32_cbnrestab; DWORD e32_nressum; DWORD e32_autodata; DWORD e32_debuginfo; DWORD e32_debuglen; DWORD e32_instpreload; DWORD e32_instdemand; DWORD e32_heapsize; BYTE e32_res3[12]; DWORD e32_winresoff; DWORD e32_winreslen; WORD e32_devid; WORD e32_ddkver; };
#pragma pack(pop)
struct IMAGE_SECTION_HEADER { char Name[8]; union { DWORD PhysicalAddress; DWORD VirtualSize; } Misc; RVA VirtualAddress; DWORD SizeOfRawData; FILEOFFSET(BYTE[SizeOfRawData]) PointerToRawData; FILEOFFSET(IMAGE_RELOCATION[NumberOfRelocations]) PointerToRelocations; FILEOFFSET(IMAGE_LINENUMBER[NumberOfLinenumbers]) PointerToLinenumbers; WORD NumberOfRelocations; WORD NumberOfLinenumbers; IMAGE_SECTION_FLAGS Characteristics; };
#pragma pack(push, 2)
struct IMAGE_SYMBOL { union { char ShortName[8]; struct { DWORD Short; DWORD Long; } Name; DWORD LongName[2]; } N; DWORD Value; SHORT SectionNumber; hex16 Type; IMAGE_SYM_CLASS StorageClass; BYTE NumberOfAuxSymbols; };
#pragma pack(pop)
#pragma pack(push, 2)
struct IMAGE_SYMBOL_EX { union { BYTE ShortName[8]; struct { DWORD Short; DWORD Long; } Name; DWORD LongName[2]; } N; DWORD Value; LONG SectionNumber; WORD Type; BYTE StorageClass; BYTE NumberOfAuxSymbols; };
#pragma pack(pop)
#pragma pack(push, 2)
union IMAGE_AUX_SYMBOL { struct { DWORD TagIndex; union { struct { WORD Linenumber; WORD Size; } LnSz; DWORD TotalSize; } Misc; union { struct { DWORD PointerToLinenumber; DWORD PointerToNextFunction; } Function; struct { WORD Dimension[4]; } Array; } FcnAry; WORD TvIndex; } Sym; struct { BYTE Name[18]; } File; struct { DWORD Length; WORD NumberOfRelocations; WORD NumberOfLinenumbers; DWORD CheckSum; SHORT Number; IMAGE_COMDAT_SELECT Selection; BYTE bReserved; SHORT HighNumber; } Section; IMAGE_AUX_SYMBOL_TOKEN_DEF TokenDef; struct { DWORD crc; BYTE rgbReserved[14]; } CRC; };
#pragma pack(pop)
#pragma pack(push, 2)
struct IMAGE_AUX_SYMBOL_TOKEN_DEF { BYTE bAuxType; BYTE bReserved; DWORD SymbolTableIndex; BYTE rgbReserved[12]; };
#pragma pack(pop)
#pragma pack(push, 2)
struct IMAGE_RELOCATION { union { RVA VirtualAddress; DWORD RelocCount; }; DWORD SymbolTableIndex; WORD Type; };
#pragma pack(pop)
#pragma pack(push, 2)
struct IMAGE_LINENUMBER { union { DWORD SymbolTableIndex; DWORD VirtualAddress; } Type; WORD Linenumber; };
#pragma pack(pop)
struct IMAGE_BASE_RELOCATION { RVA VirtualAddress; DWORD SizeOfBlock; };
struct IMAGE_ARCHIVE_MEMBER_HEADER { char Name[16]; char Date[12]; char UserID[6]; char GroupID[6]; char Mode[8]; char Size[10]; BYTE EndHeader[2]; };
struct IMAGE_EXPORT_DIRECTORY { DWORD Characteristics; time32_t TimeDateStamp; WORD MajorVersion; WORD MinorVersion; RVA(char[]) Name; DWORD Base; DWORD NumberOfFunctions; DWORD NumberOfNames; RVA(RVA(void())[NumberOfFunctions]) AddressOfFunctions; RVA(RVA(char[])[NumberOfNames]) AddressOfNames; RVA(WORD[NumberOfNames]) AddressOfNameOrdinals; };
struct IMAGE_IMPORT_BY_NAME { WORD Hint; CHAR Name[1]; };
struct IMAGE_THUNK_DATA32 { union { DWORD ForwarderString; DWORD Function; DWORD Ordinal; hex32 AddressOfData; } u1; };
struct IMAGE_THUNK_DATA64 { union { ULONGLONG ForwarderString; ULONGLONG Function; ULONGLONG Ordinal; hex64 AddressOfData; } u1; };
struct IMAGE_TLS_DIRECTORY32 { VA32(void) StartAddressOfRawData; VA32(void) EndAddressOfRawData; VA32(DWORD) AddressOfIndex; VA32(VA32(void())) AddressOfCallBacks; DWORD SizeOfZeroFill; union { IMAGE_SECTION_FLAGS Characteristics; struct { DWORD Reserved0 : 20; DWORD Alignment : 4; DWORD Reserved1 : 8; }; }; };
#pragma pack(push, 4)
struct IMAGE_TLS_DIRECTORY64 { VA64(void) StartAddressOfRawData; VA64(void) EndAddressOfRawData; VA64(DWORD) AddressOfIndex; VA64(VA64(void())) AddressOfCallBacks; DWORD SizeOfZeroFill; union { IMAGE_SECTION_FLAGS Characteristics; struct { DWORD Reserved0 : 20; DWORD Alignment : 4; DWORD Reserved1 : 8; }; }; };
#pragma pack(pop)
struct IMAGE_IMPORT_DESCRIPTOR { union { RVA(IMAGE_THUNK_DATA) Characteristics; RVA(IMAGE_THUNK_DATA) OriginalFirstThunk; }; time32_t TimeDateStamp; DWORD ForwarderChain; RVA(char[]) Name; RVA(IMAGE_THUNK_DATA) FirstThunk; };
struct IMAGE_BOUND_IMPORT_DESCRIPTOR { time32_t TimeDateStamp; ROOT16(char[]) OffsetModuleName; WORD NumberOfModuleForwarderRefs; };
struct IMAGE_BOUND_FORWARDER_REF { time32_t TimeDateStamp; ROOT16(char[]) OffsetModuleName; WORD Reserved; };
struct IMAGE_DELAYLOAD_DESCRIPTOR { union { DWORD AllAttributes; struct { DWORD RvaBased : 1; DWORD ReservedAttributes : 31; }; } Attributes; RVA(char[]) DllNameRVA; RVA(PVOID) ModuleHandleRVA; RVA(IMAGE_THUNK_DATA) ImportAddressTableRVA; RVA(IMAGE_THUNK_DATA) ImportNameTableRVA; RVA(IMAGE_THUNK_DATA) BoundImportAddressTableRVA; RVA(IMAGE_THUNK_DATA) UnloadInformationTableRVA; time32_t TimeDateStamp; };
struct IMAGE_RESOURCE_DIRECTORY { DWORD Characteristics; time32_t TimeDateStamp; WORD MajorVersion; WORD MinorVersion; WORD NumberOfNamedEntries; WORD NumberOfIdEntries; };
struct IMAGE_RESOURCE_DIRECTORY_ENTRY { union { struct { ROOT(IMAGE_RESOURCE_DIR_STRING_U) NameOffset : 31; DWORD NameIsString : 1; }; DWORD Name; WORD Id; }; union { ROOT(IMAGE_RESOURCE_DATA_ENTRY) OffsetToData; struct { ROOT(IMAGE_RESOURCE_DIRECTORY) OffsetToDirectory : 31; DWORD DataIsDirectory : 1; }; }; };
struct IMAGE_RESOURCE_DIRECTORY_STRING { WORD Length; CHAR NameString[1]; };
struct IMAGE_RESOURCE_DIR_STRING_U { WORD Length; WCHAR NameString[1]; };
struct IMAGE_RESOURCE_DATA_ENTRY { RVA(BYTE[Size]) OffsetToData; DWORD Size; DWORD CodePage; DWORD Reserved; };
struct IMAGE_LOAD_CONFIG_CODE_INTEGRITY { WORD Flags; WORD Catalog; DWORD CatalogOffset; DWORD Reserved; };
struct IMAGE_LOAD_CONFIG_DIRECTORY32 { DWORD Size; time32_t TimeDateStamp; WORD MajorVersion; WORD MinorVersion; DWORD GlobalFlagsClear; DWORD GlobalFlagsSet; DWORD CriticalSectionDefaultTimeout; DWORD DeCommitFreeBlockThreshold; DWORD DeCommitTotalFreeThreshold; VA32(VA32(void)) LockPrefixTable; DWORD MaximumAllocationSize; DWORD VirtualMemoryThreshold; DWORD ProcessHeapFlags; DWORD ProcessAffinityMask; WORD CSDVersion; hex16 DependentLoadFlags; VA32(void) EditList; VA32(hex32) SecurityCookie; VA32(RVA(void())[SEHandlerCount]) SEHandlerTable; DWORD SEHandlerCount; VA32(VA32(void())) GuardCFCheckFunctionPointer; VA32(VA32(void())) GuardCFDispatchFunctionPointer; VA32(void) GuardCFFunctionTable; DWORD GuardCFFunctionCount; IMAGE_GUARD_FLAGS GuardFlags; IMAGE_LOAD_CONFIG_CODE_INTEGRITY CodeIntegrity; VA32(void) GuardAddressTakenIatEntryTable; DWORD GuardAddressTakenIatEntryCount; VA32(void) GuardLongJumpTargetTable; DWORD GuardLongJumpTargetCount; VA32(IMAGE_DYNAMIC_RELOCATION_TABLE) DynamicValueRelocTable; VA32(void) CHPEMetadataPointer; VA32(void()) GuardRFFailureRoutine; VA32(VA32(void())) GuardRFFailureRoutineFunctionPointer; DWORD DynamicValueRelocTableOffset; WORD DynamicValueRelocTableSection; WORD Reserved2; VA32(VA32(void())) GuardRFVerifyStackPointerFunctionPointer; DWORD HotPatchTableOffset; DWORD Reserved3; VA32(IMAGE_ENCLAVE_CONFIG32) EnclaveConfigurationPointer; VA32(void) VolatileMetadataPointer; VA32(void) GuardEHContinuationTable; DWORD GuardEHContinuationCount; VA32(VA32(void())) GuardXFGCheckFunctionPointer; VA32(VA32(void())) GuardXFGDispatchFunctionPointer; VA32(VA32(void())) GuardXFGTableDispatchFunctionPointer; VA32(void) CastGuardOsDeterminedFailureMode; VA32(VA32(void())) GuardMemcpyFunctionPointer; VA32(void) UmaFunctionPointers; };
#pragma pack(push, 4)
struct IMAGE_LOAD_CONFIG_DIRECTORY64 { DWORD Size; time32_t TimeDateStamp; WORD MajorVersion; WORD MinorVersion; DWORD GlobalFlagsClear; DWORD GlobalFlagsSet; DWORD CriticalSectionDefaultTimeout; ULONGLONG DeCommitFreeBlockThreshold; ULONGLONG DeCommitTotalFreeThreshold; VA64(VA64(void)) LockPrefixTable; ULONGLONG MaximumAllocationSize; ULONGLONG VirtualMemoryThreshold; ULONGLONG ProcessAffinityMask; DWORD ProcessHeapFlags; WORD CSDVersion; hex16 DependentLoadFlags; VA64(void) EditList; VA64(hex64) SecurityCookie; VA64(RVA(void())[SEHandlerCount]) SEHandlerTable; ULONGLONG SEHandlerCount; VA64(VA64(void())) GuardCFCheckFunctionPointer; VA64(VA64(void())) GuardCFDispatchFunctionPointer; VA64(void) GuardCFFunctionTable; ULONGLONG GuardCFFunctionCount; IMAGE_GUARD_FLAGS GuardFlags; IMAGE_LOAD_CONFIG_CODE_INTEGRITY CodeIntegrity; VA64(void) GuardAddressTakenIatEntryTable; ULONGLONG GuardAddressTakenIatEntryCount; VA64(void) GuardLongJumpTargetTable; ULONGLONG GuardLongJumpTargetCount; VA64(IMAGE_DYNAMIC_RELOCATION_TABLE) DynamicValueRelocTable; VA64(void) CHPEMetadataPointer; VA64(void()) GuardRFFailureRoutine; VA64(VA64(void())) GuardRFFailureRoutineFunctionPointer; DWORD DynamicValueRelocTableOffset; WORD DynamicValueRelocTableSection; WORD Reserved2; VA64(VA64(void())) GuardRFVerifyStackPointerFunctionPointer; DWORD HotPatchTableOffset; DWORD Reserved3; VA64(IMAGE_ENCLAVE_CONFIG64) EnclaveConfigurationPointer; VA64(void) VolatileMetadataPointer; VA64(void) GuardEHContinuationTable; ULONGLONG GuardEHContinuationCount; VA64(VA64(void())) GuardXFGCheckFunctionPointer; VA64(VA64(void())) GuardXFGDispatchFunctionPointer; VA64(VA64(void())) GuardXFGTableDispatchFunctionPointer; VA64(void) CastGuardOsDeterminedFailureMode; VA64(VA64(void())) GuardMemcpyFunctionPointer; VA64(void) UmaFunctionPointers; };
#pragma pack(pop)
struct IMAGE_HOT_PATCH_INFO { DWORD Version; DWORD Size; DWORD SequenceNumber; DWORD BaseImageList; DWORD BaseImageCount; DWORD BufferOffset; DWORD ExtraPatchSize; DWORD MinSequenceNumber; DWORD Flags; };
struct IMAGE_HOT_PATCH_BASE { DWORD SequenceNumber; DWORD Flags; DWORD OriginalTimeDateStamp; DWORD OriginalCheckSum; DWORD CodeIntegrityInfo; DWORD CodeIntegritySize; DWORD PatchTable; DWORD BufferOffset; };
struct IMAGE_HOT_PATCH_HASHES { BYTE SHA256[32]; BYTE SHA1[20]; };
struct IMAGE_CE_RUNTIME_FUNCTION_ENTRY { DWORD FuncStart; DWORD PrologLen : 8; DWORD FuncLen : 22; DWORD ThirtyTwoBit : 1; DWORD ExceptionFlag : 1; };
struct IMAGE_ARM_RUNTIME_FUNCTION_ENTRY { RVA(void()) BeginAddress; union { DWORD UnwindData; struct { DWORD Flag : 2; DWORD FunctionLength : 11; DWORD Ret : 2; DWORD H : 1; DWORD Reg : 3; DWORD R : 1; DWORD L : 1; DWORD C : 1; DWORD StackAdjust : 10; }; }; };
typedef ARM64_RUNTIME_FUNCTION IMAGE_ARM64_RUNTIME_FUNCTION_ENTRY;
struct ARM64_RUNTIME_FUNCTION { RVA(void()) BeginAddress; union { DWORD UnwindData; struct { DWORD Flag : 2; DWORD FunctionLength : 11; DWORD RegF : 3; DWORD RegI : 4; DWORD H : 1; DWORD CR : 2; DWORD FrameSize : 9; }; }; };
union IMAGE_ARM64_RUNTIME_FUNCTION_ENTRY_XDATA { DWORD HeaderData; struct { DWORD FunctionLength : 18; DWORD Version : 2; DWORD ExceptionDataPresent : 1; DWORD EpilogInHeader : 1; DWORD EpilogCount : 5; DWORD CodeWords : 5; }; };
struct IMAGE_ENCLAVE_CONFIG32 { DWORD Size; DWORD MinimumRequiredConfigSize; DWORD PolicyFlags; DWORD NumberOfImports; RVA(IMAGE_ENCLAVE_IMPORT[NumberOfImports]) ImportList; DWORD ImportEntrySize; BYTE FamilyID[16]; BYTE ImageID[16]; DWORD ImageVersion; DWORD SecurityVersion; DWORD EnclaveSize; DWORD NumberOfThreads; DWORD EnclaveFlags; };
#pragma pack(push, 4)
struct IMAGE_ENCLAVE_CONFIG64 { DWORD Size; DWORD MinimumRequiredConfigSize; DWORD PolicyFlags; DWORD NumberOfImports; RVA(IMAGE_ENCLAVE_IMPORT[NumberOfImports]) ImportList; DWORD ImportEntrySize; BYTE FamilyID[16]; BYTE ImageID[16]; DWORD ImageVersion; DWORD SecurityVersion; ULONGLONG EnclaveSize; DWORD NumberOfThreads; DWORD EnclaveFlags; };
#pragma pack(pop)
struct IMAGE_ENCLAVE_IMPORT { DWORD MatchType; DWORD MinimumSecurityVersion; BYTE UniqueOrAuthorID[32]; BYTE FamilyID[16]; BYTE ImageID[16]; RVA(char[]) ImportName; DWORD Reserved; };
struct IMAGE_DEBUG_DIRECTORY { DWORD Characteristics; time32_t TimeDateStamp; WORD MajorVersion; WORD MinorVersion; IMAGE_DEBUG_TYPE Type; DWORD SizeOfData; RVA(BYTE[SizeOfData]) AddressOfRawData; FILEOFFSET(BYTE[SizeOfData]) PointerToRawData; };
struct IMAGE_COFF_SYMBOLS_HEADER { DWORD NumberOfSymbols; DWORD LvaToFirstSymbol; DWORD NumberOfLinenumbers; DWORD LvaToFirstLinenumber; DWORD RvaToFirstByteOfCode; DWORD RvaToLastByteOfCode; DWORD RvaToFirstByteOfData; DWORD RvaToLastByteOfData; };
struct FPO_DATA { DWORD ulOffStart; DWORD cbProcSize; DWORD cdwLocals; WORD cdwParams; WORD cbProlog : 8; WORD cbRegs : 3; WORD fHasSEH : 1; WORD fUseBP : 1; WORD reserved : 1; WORD cbFrame : 2; };
struct IMAGE_DEBUG_MISC { DWORD DataType; DWORD Length; BOOLEAN Unicode; BYTE Reserved[3]; BYTE Data[1]; };
struct IMAGE_FUNCTION_ENTRY { DWORD StartingAddress; DWORD EndingAddress; DWORD EndOfPrologue; };
struct IMAGE_SEPARATE_DEBUG_HEADER { WORD Signature; WORD Flags; WORD Machine; WORD Characteristics; time32_t TimeDateStamp; DWORD CheckSum; DWORD ImageBase; DWORD SizeOfImage; DWORD NumberOfSections; DWORD ExportedNamesSize; DWORD DebugDirectorySize; DWORD SectionAlignment; DWORD Reserved[2]; };
#pragma pack(push, 4)
struct NON_PAGED_DEBUG_INFO { WORD Signature; WORD Flags; DWORD Size; WORD Machine; WORD Characteristics; time32_t TimeDateStamp; DWORD CheckSum; DWORD SizeOfImage; ULONGLONG ImageBase; };
#pragma pack(pop)
struct IMAGE_ARCHITECTURE_HEADER { uint32_t AmaskValue : 1; uint32_t : 7; uint32_t AmaskShift : 8; DWORD FirstEntryRVA; };
struct IMPORT_OBJECT_HEADER { WORD Sig1; WORD Sig2; WORD Version; IMAGE_FILE_MACHINE Machine; time32_t TimeDateStamp; DWORD SizeOfData; union { WORD Ordinal; WORD Hint; }; WORD Type : 2; WORD NameType : 3; WORD Reserved : 11; };
struct IMAGE_COR20_HEADER { DWORD cb; WORD MajorRuntimeVersion; WORD MinorRuntimeVersion; IMAGE_DATA_DIRECTORY MetaData; COR20_FLAGS Flags; union { DWORD EntryPointToken; DWORD EntryPointRVA; }; IMAGE_DATA_DIRECTORY Resources; IMAGE_DATA_DIRECTORY StrongNameSignature; IMAGE_DATA_DIRECTORY CodeManagerTable; IMAGE_DATA_DIRECTORY VTableFixups; IMAGE_DATA_DIRECTORY ExportAddressTableJumps; IMAGE_DATA_DIRECTORY ManagedNativeHeader; };
struct IMAGE_DYNAMIC_RELOCATION_TABLE { DWORD Version; DWORD Size; };
#pragma pack(push, 1)
struct IMAGE_DYNAMIC_RELOCATION32 { DWORD Symbol; DWORD BaseRelocSize; };
#pragma pack(pop)
#pragma pack(push, 1)
struct IMAGE_DYNAMIC_RELOCATION64 { ULONGLONG Symbol; DWORD BaseRelocSize; };
#pragma pack(pop)
#pragma pack(push, 1)
struct IMAGE_DYNAMIC_RELOCATION32_V2 { DWORD HeaderSize; DWORD FixupInfoSize; DWORD Symbol; DWORD SymbolGroup; DWORD Flags; };
#pragma pack(pop)
#pragma pack(push, 1)
struct IMAGE_DYNAMIC_RELOCATION64_V2 { DWORD HeaderSize; DWORD FixupInfoSize; ULONGLONG Symbol; DWORD SymbolGroup; DWORD Flags; };
#pragma pack(pop)
#pragma pack(push, 1)
struct IMAGE_FUNCTION_OVERRIDE_HEADER { DWORD FuncOverrideSize; };
#pragma pack(pop)
#pragma pack(push, 1)
struct IMAGE_BDD_INFO { DWORD Version; DWORD BDDSize; };
#pragma pack(pop)
#pragma pack(push, 1)
struct IMAGE_BDD_DYNAMIC_RELOCATION { WORD Left; WORD Right; DWORD Value; };
#pragma pack(pop)
#pragma pack(push, 1)
struct IMAGE_IMPORT_CONTROL_TRANSFER_DYNAMIC_RELOCATION { DWORD PageRelativeOffset : 12; DWORD IndirectCall : 1; DWORD IATIndex : 19; };
#pragma pack(pop)
#pragma pack(push, 1)
struct IMAGE_INDIR_CONTROL_TRANSFER_DYNAMIC_RELOCATION { WORD PageRelativeOffset : 12; WORD IndirectCall : 1; WORD RexWPrefix : 1; WORD CfgCheck : 1; WORD Reserved : 1; };
#pragma pack(pop)
#pragma pack(push, 1)
struct IMAGE_SWITCHTABLE_BRANCH_DYNAMIC_RELOCATION { WORD PageRelativeOffset : 12; WORD RegisterNumber : 4; };
#pragma pack(pop)
struct ANON_OBJECT_HEADER { WORD Sig1; WORD Sig2; WORD Version; IMAGE_FILE_MACHINE Machine; time32_t TimeDateStamp; CLSID ClassID; DWORD SizeOfData; };
struct ANON_OBJECT_HEADER_BIGOBJ { WORD Sig1; WORD Sig2; WORD Version; IMAGE_FILE_MACHINE Machine; time32_t TimeDateStamp; CLSID ClassID; DWORD SizeOfData; DWORD Flags; DWORD MetaDataSize; DWORD MetaDataOffset; DWORD NumberOfSections; DWORD PointerToSymbolTable; DWORD NumberOfSymbols; };
struct WIN_CERTIFICATE { DWORD dwLength; WIN_CERT_REVISION wRevision; WIN_CERT_TYPE wCertificateType; BYTE bCertificate[1]; };
struct VS_FIXEDFILEINFO { hex32 dwSignature; DWORD dwStrucVersion; DWORD dwFileVersionMS; DWORD dwFileVersionLS; DWORD dwProductVersionMS; DWORD dwProductVersionLS; VS_FILE_FLAGS dwFileFlagsMask; VS_FILE_FLAGS dwFileFlags; VS_FILE_OS dwFileOS; VS_FILE_TYPE dwFileType; DWORD dwFileSubtype; DWORD dwFileDateMS; DWORD dwFileDateLS; };
struct ImgDelayDescr { DWORD grAttrs; RVA(char[]) rvaDLLName; RVA(PVOID) rvaHmod; RVA(IMAGE_THUNK_DATA) rvaIAT; RVA(IMAGE_THUNK_DATA) rvaINT; RVA(IMAGE_THUNK_DATA) rvaBoundIAT; RVA(IMAGE_THUNK_DATA) rvaUnloadIAT; DWORD dwTimeStamp; };
struct DelayLoadInfo { DWORD cb; struct ImgDelayDescr *pidd; FARPROC *ppfn; LPCSTR szDll; DelayLoadProc dlp; HMODULE hmodCur; FARPROC pfnCur; DWORD dwLastError; };
#ifdef _WIN64
struct LOADED_IMAGE { PSTR ModuleName; HANDLE hFile; UCHAR *MappedAddress; struct IMAGE_NT_HEADERS64 *FileHeader; struct IMAGE_SECTION_HEADER *LastRvaSection; ULONG NumberOfSections; struct IMAGE_SECTION_HEADER *Sections; ULONG Characteristics; BOOLEAN fSystemImage; BOOLEAN fDOSImage; BOOLEAN fReadOnly; UCHAR Version; LIST_ENTRY Links; ULONG SizeOfImage; };
#else
struct LOADED_IMAGE { PSTR ModuleName; HANDLE hFile; UCHAR *MappedAddress; struct IMAGE_NT_HEADERS32 *FileHeader; struct IMAGE_SECTION_HEADER *LastRvaSection; ULONG NumberOfSections; struct IMAGE_SECTION_HEADER *Sections; ULONG Characteristics; BOOLEAN fSystemImage; BOOLEAN fDOSImage; BOOLEAN fReadOnly; UCHAR Version; LIST_ENTRY Links; ULONG SizeOfImage; };
#endif
struct MODLOAD_DATA { DWORD ssize; DWORD ssig; PVOID data; DWORD size; DWORD flags; };
union LARGE_INTEGER { struct { DWORD LowPart; LONG HighPart; }; struct { DWORD LowPart; LONG HighPart; } u; LONGLONG QuadPart; };
union ULARGE_INTEGER { struct { DWORD LowPart; DWORD HighPart; }; struct { DWORD LowPart; DWORD HighPart; } u; ULONGLONG QuadPart; };
struct FILETIME { DWORD dwLowDateTime; DWORD dwHighDateTime; };
struct SYSTEMTIME { WORD wYear; WORD wMonth; WORD wDayOfWeek; WORD wDay; WORD wHour; WORD wMinute; WORD wSecond; WORD wMilliseconds; };
struct TIME_ZONE_INFORMATION { LONG Bias; WCHAR StandardName[32]; SYSTEMTIME StandardDate; LONG StandardBias; WCHAR DaylightName[32]; SYSTEMTIME DaylightDate; LONG DaylightBias; };
struct DYNAMIC_TIME_ZONE_INFORMATION { LONG Bias; WCHAR StandardName[32]; SYSTEMTIME StandardDate; LONG StandardBias; WCHAR DaylightName[32]; SYSTEMTIME DaylightDate; LONG DaylightBias; WCHAR TimeZoneKeyName[128]; BOOLEAN DynamicDaylightTimeDisabled; };
struct LUID { DWORD LowPart; LONG HighPart; };
struct __declspec(align(16)) M128A { ULONGLONG Low; LONGLONG High; };
#ifdef _WIN64
struct __declspec(align(16)) XSAVE_FORMAT { WORD ControlWord; WORD StatusWord; BYTE TagWord; BYTE Reserved1; WORD ErrorOpcode; DWORD ErrorOffset; WORD ErrorSelector; WORD Reserved2; DWORD DataOffset; WORD DataSelector; WORD Reserved3; DWORD MxCsr; DWORD MxCsr_Mask; M128A FloatRegisters[8]; M128A XmmRegisters[16]; BYTE Reserved4[96]; };
#else
struct __declspec(align(16)) XSAVE_FORMAT { WORD ControlWord; WORD StatusWord; BYTE TagWord; BYTE Reserved1; WORD ErrorOpcode; DWORD ErrorOffset; WORD ErrorSelector; WORD Reserved2; DWORD DataOffset; WORD DataSelector; WORD Reserved3; DWORD MxCsr; DWORD MxCsr_Mask; M128A FloatRegisters[8]; M128A XmmRegisters[8]; BYTE Reserved4[224]; };
#endif
struct XSAVE_AREA_HEADER { DWORD64 Mask; DWORD64 CompactionMask; DWORD64 Reserved2[6]; };
struct __declspec(align(16)) XSAVE_AREA { XSAVE_FORMAT LegacyState; XSAVE_AREA_HEADER Header; };
#ifdef _WIN64
struct __declspec(align(16)) CONTEXT { DWORD64 P1Home; DWORD64 P2Home; DWORD64 P3Home; DWORD64 P4Home; DWORD64 P5Home; DWORD64 P6Home; CONTEXT_FLAGS ContextFlags; DWORD MxCsr; WORD SegCs; WORD SegDs; WORD SegEs; WORD SegFs; WORD SegGs; WORD SegSs; hex32 EFlags; DWORD64 Dr0; DWORD64 Dr1; DWORD64 Dr2; DWORD64 Dr3; DWORD64 Dr6; DWORD64 Dr7; DWORD64 Rax; DWORD64 Rcx; DWORD64 Rdx; DWORD64 Rbx; DWORD64 Rsp; DWORD64 Rbp; DWORD64 Rsi; DWORD64 Rdi; DWORD64 R8; DWORD64 R9; DWORD64 R10; DWORD64 R11; DWORD64 R12; DWORD64 R13; DWORD64 R14; DWORD64 R15; DWORD64 Rip; union { XSAVE_FORMAT FltSave; struct { M128A Header[2]; M128A Legacy[8]; M128A Xmm0; M128A Xmm1; M128A Xmm2; M128A Xmm3; M128A Xmm4; M128A Xmm5; M128A Xmm6; M128A Xmm7; M128A Xmm8; M128A Xmm9; M128A Xmm10; M128A Xmm11; M128A Xmm12; M128A Xmm13; M128A Xmm14; M128A Xmm15; }; }; M128A VectorRegister[26]; DWORD64 VectorControl; DWORD64 DebugControl; DWORD64 LastBranchToRip; DWORD64 LastBranchFromRip; DWORD64 LastExceptionToRip; DWORD64 LastExceptionFromRip; };
#else
struct CONTEXT { CONTEXT_FLAGS ContextFlags; DWORD Dr0; DWORD Dr1; DWORD Dr2; DWORD Dr3; DWORD Dr6; DWORD Dr7; FLOATING_SAVE_AREA FloatSave; DWORD SegGs; DWORD SegFs; DWORD SegEs; DWORD SegDs; DWORD Edi; DWORD Esi; DWORD Ebx; DWORD Edx; DWORD Ecx; DWORD Eax; DWORD Ebp; DWORD Eip; DWORD SegCs; hex32 EFlags; DWORD Esp; DWORD SegSs; BYTE ExtendedRegisters[512]; };
#endif
struct WOW64_CONTEXT { CONTEXT_X86_FLAGS ContextFlags; DWORD Dr0; DWORD Dr1; DWORD Dr2; DWORD Dr3; DWORD Dr6; DWORD Dr7; WOW64_FLOATING_SAVE_AREA FloatSave; DWORD SegGs; DWORD SegFs; DWORD SegEs; DWORD SegDs; DWORD Edi; DWORD Esi; DWORD Ebx; DWORD Edx; DWORD Ecx; DWORD Eax; DWORD Ebp; DWORD Eip; DWORD SegCs; hex32 EFlags; DWORD Esp; DWORD SegSs; BYTE ExtendedRegisters[512]; };
struct WOW64_FLOATING_SAVE_AREA { DWORD ControlWord; DWORD StatusWord; DWORD TagWord; DWORD ErrorOffset; DWORD ErrorSelector; DWORD DataOffset; DWORD DataSelector; BYTE RegisterArea[80]; DWORD Cr0NpxState; };
struct __declspec(align(16)) ARM64_NT_CONTEXT { CONTEXT_ARM64_FLAGS ContextFlags; DWORD Cpsr; union { struct { DWORD64 X0; DWORD64 X1; DWORD64 X2; DWORD64 X3; DWORD64 X4; DWORD64 X5; DWORD64 X6; DWORD64 X7; DWORD64 X8; DWORD64 X9; DWORD64 X10; DWORD64 X11; DWORD64 X12; DWORD64 X13; DWORD64 X14; DWORD64 X15; DWORD64 X16; DWORD64 X17; DWORD64 X18; DWORD64 X19; DWORD64 X20; DWORD64 X21; DWORD64 X22; DWORD64 X23; DWORD64 X24; DWORD64 X25; DWORD64 X26; DWORD64 X27; DWORD64 X28; DWORD64 Fp; DWORD64 Lr; }; DWORD64 X[31]; }; DWORD64 Sp; DWORD64 Pc; ARM64_NT_NEON128 V[32]; DWORD Fpcr; DWORD Fpsr; DWORD Bcr[8]; DWORD64 Bvr[8]; DWORD Wcr[2]; DWORD64 Wvr[2]; };
union ARM64_NT_NEON128 { struct { ULONGLONG Low; LONGLONG High; }; double D[2]; float S[4]; WORD H[8]; BYTE B[16]; };
struct LDT_ENTRY { WORD LimitLow; WORD BaseLow; union { struct { BYTE BaseMid; BYTE Flags1; BYTE Flags2; BYTE BaseHi; } Bytes; struct { DWORD BaseMid : 8; DWORD Type : 5; DWORD Dpl : 2; DWORD Pres : 1; DWORD LimitHi : 4; DWORD Sys : 1; DWORD Reserved_0 : 1; DWORD Default_Big : 1; DWORD Granularity : 1; DWORD BaseHi : 8; } Bits; } HighWord; };
struct EXCEPTION_RECORD { NTSTATUS ExceptionCode; EXCEPTION_FLAGS ExceptionFlags; struct EXCEPTION_RECORD *ExceptionRecord; PVOID ExceptionAddress; DWORD NumberParameters; ULONG_PTR ExceptionInformation[15]; };
struct EXCEPTION_RECORD32 { NTSTATUS ExceptionCode; EXCEPTION_FLAGS ExceptionFlags; hex32 ExceptionRecord; hex32 ExceptionAddress; DWORD NumberParameters; DWORD ExceptionInformation[15]; };
struct EXCEPTION_RECORD64 { NTSTATUS ExceptionCode; EXCEPTION_FLAGS ExceptionFlags; hex64 ExceptionRecord; hex64 ExceptionAddress; DWORD NumberParameters; DWORD __unusedAlignment; DWORD64 ExceptionInformation[15]; };
struct EXCEPTION_POINTERS { struct EXCEPTION_RECORD *ExceptionRecord; struct CONTEXT *ContextRecord; };
#ifdef _WIN64
struct DISPATCHER_CONTEXT { DWORD64 ControlPc; DWORD64 ImageBase; RUNTIME_FUNCTION *FunctionEntry; DWORD64 EstablisherFrame; DWORD64 TargetIp; struct CONTEXT *ContextRecord; PEXCEPTION_ROUTINE LanguageHandler; PVOID HandlerData; struct UNWIND_HISTORY_TABLE *HistoryTable; DWORD ScopeIndex; DWORD Fill0; };
#endif
#ifdef _WIN64
struct KNONVOLATILE_CONTEXT_POINTERS { union { struct M128A *FloatingContext[16]; struct { struct M128A *Xmm0; struct M128A *Xmm1; struct M128A *Xmm2; struct M128A *Xmm3; struct M128A *Xmm4; struct M128A *Xmm5; struct M128A *Xmm6; struct M128A *Xmm7; struct M128A *Xmm8; struct M128A *Xmm9; struct M128A *Xmm10; struct M128A *Xmm11; struct M128A *Xmm12; struct M128A *Xmm13; struct M128A *Xmm14; struct M128A *Xmm15; }; }; union { uint64_t *IntegerContext[16]; struct { uint64_t *Rax; uint64_t *Rcx; uint64_t *Rdx; uint64_t *Rbx; uint64_t *Rsp; uint64_t *Rbp; uint64_t *Rsi; uint64_t *Rdi; uint64_t *R8; uint64_t *R9; uint64_t *R10; uint64_t *R11; uint64_t *R12; uint64_t *R13; uint64_t *R14; uint64_t *R15; }; }; };
#else
struct KNONVOLATILE_CONTEXT_POINTERS { DWORD Dummy; };
#endif
#ifdef _WIN64
struct UNWIND_HISTORY_TABLE { DWORD Count; BYTE LocalHint; BYTE GlobalHint; BYTE Search; BYTE Once; ULONG_PTR LowAddress; ULONG_PTR HighAddress; UNWIND_HISTORY_TABLE_ENTRY Entry[12]; };
#endif
#ifdef _WIN64
union __declspec(align(16)) SLIST_HEADER { struct { ULONGLONG Alignment; ULONGLONG Region; }; struct { ULONGLONG Depth : 16; ULONGLONG Sequence : 48; ULONGLONG Reserved : 4; ULONGLONG NextEntry : 60; } HeaderX64; };
#else
union SLIST_HEADER { ULONGLONG Alignment; struct { SINGLE_LIST_ENTRY Next; WORD Depth; WORD CpuId; }; };
#endif
#ifdef _WIN64
struct __declspec(align(16)) SLIST_ENTRY { struct SLIST_ENTRY *Next; };
#else
typedef SINGLE_LIST_ENTRY SLIST_ENTRY;
#endif
struct NT_TIB32 { DWORD ExceptionList; DWORD StackBase; DWORD StackLimit; DWORD SubSystemTib; union { DWORD FiberData; DWORD Version; }; DWORD ArbitraryUserPointer; DWORD Self; };
struct NT_TIB64 { DWORD64 ExceptionList; DWORD64 StackBase; DWORD64 StackLimit; DWORD64 SubSystemTib; union { DWORD64 FiberData; DWORD Version; }; DWORD64 ArbitraryUserPointer; DWORD64 Self; };
struct GROUP_AFFINITY { KAFFINITY Mask; WORD Group; WORD Reserved[3]; };
struct TP_CALLBACK_ENVIRON_V3 { TP_VERSION Version; struct _TP_POOL *Pool; struct _TP_CLEANUP_GROUP *CleanupGroup; PTP_CLEANUP_GROUP_CANCEL_CALLBACK CleanupGroupCancelCallback; PVOID RaceDll; struct _ACTIVATION_CONTEXT *ActivationContext; PTP_SIMPLE_CALLBACK FinalizationCallback; union { DWORD Flags; struct { DWORD LongFunction : 1; DWORD Persistent : 1; DWORD Private : 30; } s; } u; TP_CALLBACK_PRIORITY CallbackPriority; DWORD Size; };
struct TP_POOL_STACK_INFORMATION { SIZE_T StackReserve; SIZE_T StackCommit; };
struct SECURITY_ATTRIBUTES { DWORD nLength; LPVOID lpSecurityDescriptor; BOOL bInheritHandle; };
struct SECURITY_DESCRIPTOR { BYTE Revision; BYTE Sbz1; SD_CONTROL Control; PSID Owner; PSID Group; struct ACL *Sacl; struct ACL *Dacl; };
struct SECURITY_DESCRIPTOR_RELATIVE { BYTE Revision; BYTE Sbz1; SD_CONTROL Control; OFFSET(SID) Owner; OFFSET(SID) Group; OFFSET(ACL) Sacl; OFFSET(ACL) Dacl; };
struct SID { BYTE Revision; BYTE SubAuthorityCount; SID_IDENTIFIER_AUTHORITY IdentifierAuthority; DWORD SubAuthority[1]; };
struct SID_IDENTIFIER_AUTHORITY { BYTE Value[6]; };
struct SID_AND_ATTRIBUTES { PSID Sid; GROUP_FLAGS Attributes; };
struct ACL { BYTE AclRevision; BYTE Sbz1; WORD AclSize; WORD AceCount; WORD Sbz2; };
struct ACE_HEADER { ACE_TYPE AceType; ACE_FLAGS AceFlags; WORD AceSize; };
struct ACCESS_ALLOWED_ACE { ACE_HEADER Header; ACCESS_MASK Mask; DWORD SidStart; };
struct ACCESS_DENIED_ACE { ACE_HEADER Header; ACCESS_MASK Mask; DWORD SidStart; };
struct SYSTEM_AUDIT_ACE { ACE_HEADER Header; ACCESS_MASK Mask; DWORD SidStart; };
struct SYSTEM_MANDATORY_LABEL_ACE { ACE_HEADER Header; ACCESS_MASK Mask; DWORD SidStart; };
struct ACCESS_ALLOWED_OBJECT_ACE { ACE_HEADER Header; ACCESS_MASK Mask; DWORD Flags; GUID ObjectType; GUID InheritedObjectType; DWORD SidStart; };
struct ACCESS_DENIED_OBJECT_ACE { ACE_HEADER Header; ACCESS_MASK Mask; DWORD Flags; GUID ObjectType; GUID InheritedObjectType; DWORD SidStart; };
struct SYSTEM_AUDIT_OBJECT_ACE { ACE_HEADER Header; ACCESS_MASK Mask; DWORD Flags; GUID ObjectType; GUID InheritedObjectType; DWORD SidStart; };
struct ACCESS_ALLOWED_CALLBACK_ACE { ACE_HEADER Header; ACCESS_MASK Mask; DWORD SidStart; };
struct LUID_AND_ATTRIBUTES { LUID Luid; PRIVILEGE_FLAGS Attributes; };
struct TOKEN_PRIVILEGES { DWORD PrivilegeCount; LUID_AND_ATTRIBUTES Privileges[1]; };
struct TOKEN_USER { SID_AND_ATTRIBUTES User; };
struct TOKEN_GROUPS { DWORD GroupCount; SID_AND_ATTRIBUTES Groups[1]; };
struct TOKEN_OWNER { PSID Owner; };
struct TOKEN_PRIMARY_GROUP { PSID PrimaryGroup; };
struct TOKEN_DEFAULT_DACL { struct ACL *DefaultDacl; };
struct TOKEN_SOURCE { CHAR SourceName[8]; LUID SourceIdentifier; };
struct TOKEN_STATISTICS { LUID TokenId; LUID AuthenticationId; LARGE_INTEGER ExpirationTime; TOKEN_TYPE TokenType; SECURITY_IMPERSONATION_LEVEL ImpersonationLevel; DWORD DynamicCharged; DWORD DynamicAvailable; DWORD GroupCount; DWORD PrivilegeCount; LUID ModifiedId; };
struct TOKEN_CONTROL { LUID TokenId; LUID AuthenticationId; LUID ModifiedId; TOKEN_SOURCE TokenSource; };
struct TOKEN_ELEVATION { DWORD TokenIsElevated; };
struct TOKEN_LINKED_TOKEN { HANDLE LinkedToken; };
struct TOKEN_MANDATORY_LABEL { SID_AND_ATTRIBUTES Label; };
struct TOKEN_MANDATORY_POLICY { DWORD Policy; };
struct TOKEN_ORIGIN { LUID OriginatingLogonSession; };
struct TOKEN_ACCESS_INFORMATION { struct SID_AND_ATTRIBUTES_HASH *SidHash; struct SID_AND_ATTRIBUTES_HASH *RestrictedSidHash; struct TOKEN_PRIVILEGES *Privileges; LUID AuthenticationId; TOKEN_TYPE TokenType; SECURITY_IMPERSONATION_LEVEL ImpersonationLevel; TOKEN_MANDATORY_POLICY MandatoryPolicy; DWORD Flags; DWORD AppContainerNumber; PSID PackageSid; struct SID_AND_ATTRIBUTES_HASH *CapabilitiesHash; PSID TrustLevelSid; void *SecurityAttributes; };
struct TOKEN_APPCONTAINER_INFORMATION { PSID TokenAppContainer; };
struct PRIVILEGE_SET { DWORD PrivilegeCount; DWORD Control; LUID_AND_ATTRIBUTES Privilege[1]; };
struct GENERIC_MAPPING { ACCESS_MASK GenericRead; ACCESS_MASK GenericWrite; ACCESS_MASK GenericExecute; ACCESS_MASK GenericAll; };
struct OBJECT_TYPE_LIST { WORD Level; WORD Sbz; GUID *ObjectType; };
struct SECURITY_QUALITY_OF_SERVICE { DWORD Length; SECURITY_IMPERSONATION_LEVEL ImpersonationLevel; SECURITY_CONTEXT_TRACKING_MODE ContextTrackingMode; BOOLEAN EffectiveOnly; };
struct CLAIM_SECURITY_ATTRIBUTE_V1 { PWSTR Name; WORD ValueType; WORD Reserved; DWORD Flags; DWORD ValueCount; union { int64_t *pInt64; uint64_t *pUint64; PWSTR *ppString; struct CLAIM_SECURITY_ATTRIBUTE_FQBN_VALUE *pFqbn; struct CLAIM_SECURITY_ATTRIBUTE_OCTET_STRING_VALUE *pOctetString; } Values; };
struct CLAIM_SECURITY_ATTRIBUTES_INFORMATION { WORD Version; WORD Reserved; DWORD AttributeCount; union { struct CLAIM_SECURITY_ATTRIBUTE_V1 *pAttributeV1; } Attribute; };
struct EXPLICIT_ACCESS_W { DWORD grfAccessPermissions; ACCESS_MODE grfAccessMode; DWORD grfInheritance; TRUSTEE_W Trustee; };
struct TRUSTEE_W { struct TRUSTEE_W *pMultipleTrustee; MULTIPLE_TRUSTEE_OPERATION MultipleTrusteeOperation; TRUSTEE_FORM TrusteeForm; TRUSTEE_TYPE TrusteeType; LPWCH ptstrName; };
enum TOKEN_INFORMATION_CLASS { TokenUser = 1, TokenGroups, TokenPrivileges, TokenOwner, TokenPrimaryGroup, TokenDefaultDacl, TokenSource, TokenType, TokenImpersonationLevel, TokenStatistics, TokenRestrictedSids, TokenSessionId, TokenGroupsAndPrivileges, TokenSessionReference, TokenSandBoxInert, TokenAuditPolicy, TokenOrigin, TokenElevationType, TokenLinkedToken, TokenElevation, TokenHasRestrictions, TokenAccessInformation, TokenVirtualizationAllowed, TokenVirtualizationEnabled, TokenIntegrityLevel, TokenUIAccess, TokenMandatoryPolicy, TokenLogonSid, TokenIsAppContainer, TokenCapabilities, TokenAppContainerSid, TokenAppContainerNumber, TokenUserClaimAttributes, TokenDeviceClaimAttributes, TokenRestrictedUserClaimAttributes, TokenRestrictedDeviceClaimAttributes, TokenDeviceGroups, TokenRestrictedDeviceGroups, TokenSecurityAttributes, TokenIsRestricted, TokenProcessTrustLevel, TokenPrivateNameSpace, TokenSingletonAttributes, TokenBnoIsolation, TokenChildProcessFlags, TokenIsLessPrivilegedAppContainer, TokenIsSandboxed, TokenIsAppSilo, TokenLoggingInformation, TokenLearningMode, TokenIsSystemManagedAdmin, TokenIsInstaller, TokenHasTamperProtection, TokenAppIdentitySid, TokenAppInstanceSid, TokenAppSuiteSid, TokenEntitlements, MaxTokenInfoClass };
struct SECURITY_CAPABILITIES { PSID AppContainerSid; struct SID_AND_ATTRIBUTES *Capabilities; DWORD CapabilityCount; DWORD Reserved; };
struct CREDENTIALW { DWORD Flags; DWORD Type; LPWSTR TargetName; LPWSTR Comment; FILETIME LastWritten; DWORD CredentialBlobSize; BYTE *CredentialBlob; DWORD Persist; DWORD AttributeCount; struct CREDENTIAL_ATTRIBUTEW *Attributes; LPWSTR TargetAlias; LPWSTR UserName; };
struct CREDENTIAL_ATTRIBUTEW { LPWSTR Keyword; DWORD Flags; DWORD ValueSize; BYTE *Value; };
struct STARTUPINFOA { DWORD cb; LPSTR lpReserved; LPSTR lpDesktop; LPSTR lpTitle; DWORD dwX; DWORD dwY; DWORD dwXSize; DWORD dwYSize; DWORD dwXCountChars; DWORD dwYCountChars; DWORD dwFillAttribute; STARTUP_FLAGS dwFlags; WORD wShowWindow; WORD cbReserved2; BYTE *lpReserved2; HANDLE hStdInput; HANDLE hStdOutput; HANDLE hStdError; };
struct STARTUPINFOW { DWORD cb; LPWSTR lpReserved; LPWSTR lpDesktop; LPWSTR lpTitle; DWORD dwX; DWORD dwY; DWORD dwXSize; DWORD dwYSize; DWORD dwXCountChars; DWORD dwYCountChars; DWORD dwFillAttribute; STARTUP_FLAGS dwFlags; WORD wShowWindow; WORD cbReserved2; BYTE *lpReserved2; HANDLE hStdInput; HANDLE hStdOutput; HANDLE hStdError; };
struct STARTUPINFOEXA { STARTUPINFOA StartupInfo; struct _PROC_THREAD_ATTRIBUTE_LIST *lpAttributeList; };
struct STARTUPINFOEXW { STARTUPINFOW StartupInfo; struct _PROC_THREAD_ATTRIBUTE_LIST *lpAttributeList; };
struct PROCESS_INFORMATION { HANDLE hProcess; HANDLE hThread; DWORD dwProcessId; DWORD dwThreadId; };
struct OVERLAPPED { ULONG_PTR Internal; ULONG_PTR InternalHigh; union { struct { DWORD Offset; DWORD OffsetHigh; }; PVOID Pointer; }; HANDLE hEvent; };
struct OVERLAPPED_ENTRY { ULONG_PTR lpCompletionKey; struct OVERLAPPED *lpOverlapped; ULONG_PTR Internal; DWORD dwNumberOfBytesTransferred; };
struct WIN32_FIND_DATAA { FILE_ATTRIBUTES dwFileAttributes; FILETIME ftCreationTime; FILETIME ftLastAccessTime; FILETIME ftLastWriteTime; DWORD nFileSizeHigh; DWORD nFileSizeLow; DWORD dwReserved0; DWORD dwReserved1; CHAR cFileName[260]; CHAR cAlternateFileName[14]; };
struct WIN32_FIND_DATAW { FILE_ATTRIBUTES dwFileAttributes; FILETIME ftCreationTime; FILETIME ftLastAccessTime; FILETIME ftLastWriteTime; DWORD nFileSizeHigh; DWORD nFileSizeLow; DWORD dwReserved0; DWORD dwReserved1; WCHAR cFileName[260]; WCHAR cAlternateFileName[14]; };
struct WIN32_FIND_STREAM_DATA { LARGE_INTEGER StreamSize; WCHAR cStreamName[296]; };
struct WIN32_FILE_ATTRIBUTE_DATA { FILE_ATTRIBUTES dwFileAttributes; FILETIME ftCreationTime; FILETIME ftLastAccessTime; FILETIME ftLastWriteTime; DWORD nFileSizeHigh; DWORD nFileSizeLow; };
struct BY_HANDLE_FILE_INFORMATION { FILE_ATTRIBUTES dwFileAttributes; FILETIME ftCreationTime; FILETIME ftLastAccessTime; FILETIME ftLastWriteTime; DWORD dwVolumeSerialNumber; DWORD nFileSizeHigh; DWORD nFileSizeLow; DWORD nNumberOfLinks; DWORD nFileIndexHigh; DWORD nFileIndexLow; };
struct PROCESSENTRY32 { DWORD dwSize; DWORD cntUsage; DWORD th32ProcessID; ULONG_PTR th32DefaultHeapID; DWORD th32ModuleID; DWORD cntThreads; DWORD th32ParentProcessID; LONG pcPriClassBase; DWORD dwFlags; CHAR szExeFile[260]; };
struct PROCESSENTRY32W { DWORD dwSize; DWORD cntUsage; DWORD th32ProcessID; ULONG_PTR th32DefaultHeapID; DWORD th32ModuleID; DWORD cntThreads; DWORD th32ParentProcessID; LONG pcPriClassBase; DWORD dwFlags; WCHAR szExeFile[260]; };
struct THREADENTRY32 { DWORD dwSize; DWORD cntUsage; DWORD th32ThreadID; DWORD th32OwnerProcessID; LONG tpBasePri; LONG tpDeltaPri; DWORD dwFlags; };
struct MODULEENTRY32 { DWORD dwSize; DWORD th32ModuleID; DWORD th32ProcessID; DWORD GlblcntUsage; DWORD ProccntUsage; BYTE *modBaseAddr; DWORD modBaseSize; HMODULE hModule; char szModule[256]; char szExePath[260]; };
struct MODULEENTRY32W { DWORD dwSize; DWORD th32ModuleID; DWORD th32ProcessID; DWORD GlblcntUsage; DWORD ProccntUsage; BYTE *modBaseAddr; DWORD modBaseSize; HMODULE hModule; WCHAR szModule[256]; WCHAR szExePath[260]; };
struct HEAPENTRY32 { SIZE_T dwSize; HANDLE hHandle; ULONG_PTR dwAddress; SIZE_T dwBlockSize; DWORD dwFlags; DWORD dwLockCount; DWORD dwResvd; DWORD th32ProcessID; ULONG_PTR th32HeapID; };
struct HEAPLIST32 { SIZE_T dwSize; DWORD th32ProcessID; ULONG_PTR th32HeapID; DWORD dwFlags; };
struct MODULEINFO { LPVOID lpBaseOfDll; DWORD SizeOfImage; LPVOID EntryPoint; };
#ifdef _WIN64
struct MEMORY_BASIC_INFORMATION { PVOID BaseAddress; PVOID AllocationBase; PAGE_PROTECTION AllocationProtect; WORD PartitionId; hex64 RegionSize; MEM_STATE State; PAGE_PROTECTION Protect; MEM_TYPE Type; };
#else
struct MEMORY_BASIC_INFORMATION { PVOID BaseAddress; PVOID AllocationBase; PAGE_PROTECTION AllocationProtect; SIZE_T RegionSize; MEM_STATE State; PAGE_PROTECTION Protect; MEM_TYPE Type; };
#endif
struct MEMORY_BASIC_INFORMATION32 { DWORD BaseAddress; DWORD AllocationBase; PAGE_PROTECTION AllocationProtect; DWORD RegionSize; MEM_STATE State; PAGE_PROTECTION Protect; MEM_TYPE Type; };
struct __declspec(align(16)) MEMORY_BASIC_INFORMATION64 { hex64 BaseAddress; hex64 AllocationBase; PAGE_PROTECTION AllocationProtect; DWORD __alignment1; hex64 RegionSize; MEM_STATE State; PAGE_PROTECTION Protect; MEM_TYPE Type; DWORD __alignment2; };
struct SYSTEM_INFO { union { DWORD dwOemId; struct { PROCESSOR_ARCHITECTURE wProcessorArchitecture; WORD wReserved; }; }; DWORD dwPageSize; LPVOID lpMinimumApplicationAddress; LPVOID lpMaximumApplicationAddress; DWORD_PTR dwActiveProcessorMask; DWORD dwNumberOfProcessors; DWORD dwProcessorType; DWORD dwAllocationGranularity; WORD wProcessorLevel; WORD wProcessorRevision; };
struct MEMORYSTATUSEX { DWORD dwLength; DWORD dwMemoryLoad; DWORDLONG ullTotalPhys; DWORDLONG ullAvailPhys; DWORDLONG ullTotalPageFile; DWORDLONG ullAvailPageFile; DWORDLONG ullTotalVirtual; DWORDLONG ullAvailVirtual; DWORDLONG ullAvailExtendedVirtual; };
struct MEMORYSTATUS { DWORD dwLength; DWORD dwMemoryLoad; SIZE_T dwTotalPhys; SIZE_T dwAvailPhys; SIZE_T dwTotalPageFile; SIZE_T dwAvailPageFile; SIZE_T dwTotalVirtual; SIZE_T dwAvailVirtual; };
struct PERFORMANCE_INFORMATION { DWORD cb; SIZE_T CommitTotal; SIZE_T CommitLimit; SIZE_T CommitPeak; SIZE_T PhysicalTotal; SIZE_T PhysicalAvailable; SIZE_T SystemCache; SIZE_T KernelTotal; SIZE_T KernelPaged; SIZE_T KernelNonpaged; SIZE_T PageSize; DWORD HandleCount; DWORD ProcessCount; DWORD ThreadCount; };
struct PROCESS_MEMORY_COUNTERS { DWORD cb; DWORD PageFaultCount; SIZE_T PeakWorkingSetSize; SIZE_T WorkingSetSize; SIZE_T QuotaPeakPagedPoolUsage; SIZE_T QuotaPagedPoolUsage; SIZE_T QuotaPeakNonPagedPoolUsage; SIZE_T QuotaNonPagedPoolUsage; SIZE_T PagefileUsage; SIZE_T PeakPagefileUsage; };
struct PROCESS_MEMORY_COUNTERS_EX { DWORD cb; DWORD PageFaultCount; SIZE_T PeakWorkingSetSize; SIZE_T WorkingSetSize; SIZE_T QuotaPeakPagedPoolUsage; SIZE_T QuotaPagedPoolUsage; SIZE_T QuotaPeakNonPagedPoolUsage; SIZE_T QuotaNonPagedPoolUsage; SIZE_T PagefileUsage; SIZE_T PeakPagefileUsage; SIZE_T PrivateUsage; };
struct PSAPI_WORKING_SET_EX_INFORMATION { PVOID VirtualAddress; PSAPI_WORKING_SET_EX_BLOCK VirtualAttributes; };
struct WIN32_MEMORY_RANGE_ENTRY { PVOID VirtualAddress; SIZE_T NumberOfBytes; };
struct OSVERSIONINFOA { DWORD dwOSVersionInfoSize; DWORD dwMajorVersion; DWORD dwMinorVersion; DWORD dwBuildNumber; VER_PLATFORM dwPlatformId; CHAR szCSDVersion[128]; };
struct OSVERSIONINFOW { DWORD dwOSVersionInfoSize; DWORD dwMajorVersion; DWORD dwMinorVersion; DWORD dwBuildNumber; VER_PLATFORM dwPlatformId; WCHAR szCSDVersion[128]; };
struct OSVERSIONINFOEXA { DWORD dwOSVersionInfoSize; DWORD dwMajorVersion; DWORD dwMinorVersion; DWORD dwBuildNumber; VER_PLATFORM dwPlatformId; CHAR szCSDVersion[128]; WORD wServicePackMajor; WORD wServicePackMinor; VER_SUITE wSuiteMask; VER_PRODUCT_TYPE wProductType; BYTE wReserved; };
struct OSVERSIONINFOEXW { DWORD dwOSVersionInfoSize; DWORD dwMajorVersion; DWORD dwMinorVersion; DWORD dwBuildNumber; VER_PLATFORM dwPlatformId; WCHAR szCSDVersion[128]; WORD wServicePackMajor; WORD wServicePackMinor; VER_SUITE wSuiteMask; VER_PRODUCT_TYPE wProductType; BYTE wReserved; };
struct SERVICE_STATUS { SERVICE_TYPE dwServiceType; SERVICE_STATE dwCurrentState; SERVICE_ACCEPT dwControlsAccepted; WIN32_ERROR dwWin32ExitCode; DWORD dwServiceSpecificExitCode; DWORD dwCheckPoint; DWORD dwWaitHint; };
struct SERVICE_STATUS_PROCESS { SERVICE_TYPE dwServiceType; SERVICE_STATE dwCurrentState; SERVICE_ACCEPT dwControlsAccepted; WIN32_ERROR dwWin32ExitCode; DWORD dwServiceSpecificExitCode; DWORD dwCheckPoint; DWORD dwWaitHint; DWORD dwProcessId; DWORD dwServiceFlags; };
struct SERVICE_TABLE_ENTRYA { LPSTR lpServiceName; LPSERVICE_MAIN_FUNCTIONA lpServiceProc; };
struct SERVICE_TABLE_ENTRYW { LPWSTR lpServiceName; LPSERVICE_MAIN_FUNCTIONW lpServiceProc; };
struct QUERY_SERVICE_CONFIGA { SERVICE_TYPE dwServiceType; SERVICE_START dwStartType; SERVICE_ERROR dwErrorControl; LPSTR lpBinaryPathName; LPSTR lpLoadOrderGroup; DWORD dwTagId; LPSTR lpDependencies; LPSTR lpServiceStartName; LPSTR lpDisplayName; };
struct QUERY_SERVICE_CONFIGW { SERVICE_TYPE dwServiceType; SERVICE_START dwStartType; SERVICE_ERROR dwErrorControl; LPWSTR lpBinaryPathName; LPWSTR lpLoadOrderGroup; DWORD dwTagId; LPWSTR lpDependencies; LPWSTR lpServiceStartName; LPWSTR lpDisplayName; };
struct ENUM_SERVICE_STATUSW { LPWSTR lpServiceName; LPWSTR lpDisplayName; SERVICE_STATUS ServiceStatus; };
struct ENUM_SERVICE_STATUS_PROCESSW { LPWSTR lpServiceName; LPWSTR lpDisplayName; SERVICE_STATUS_PROCESS ServiceStatusProcess; };
struct SERVICE_DESCRIPTIONW { LPWSTR lpDescription; };
struct SERVICE_FAILURE_ACTIONSW { DWORD dwResetPeriod; LPWSTR lpRebootMsg; LPWSTR lpCommand; DWORD cActions; struct SC_ACTION *lpsaActions; };
struct SC_ACTION { SC_ACTION_TYPE Type; DWORD Delay; };
struct SERVICE_NOTIFY_2W { DWORD dwVersion; PFN_SC_NOTIFY_CALLBACK pfnNotifyCallback; PVOID pContext; DWORD dwNotificationStatus; SERVICE_STATUS_PROCESS ServiceStatus; DWORD dwNotificationTriggered; LPWSTR pszServiceNames; };
struct IO_COUNTERS { ULONGLONG ReadOperationCount; ULONGLONG WriteOperationCount; ULONGLONG OtherOperationCount; ULONGLONG ReadTransferCount; ULONGLONG WriteTransferCount; ULONGLONG OtherTransferCount; };
struct JOBOBJECT_BASIC_LIMIT_INFORMATION { LARGE_INTEGER PerProcessUserTimeLimit; LARGE_INTEGER PerJobUserTimeLimit; JOB_LIMIT_FLAGS LimitFlags; SIZE_T MinimumWorkingSetSize; SIZE_T MaximumWorkingSetSize; DWORD ActiveProcessLimit; ULONG_PTR Affinity; DWORD PriorityClass; DWORD SchedulingClass; };
struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION { JOBOBJECT_BASIC_LIMIT_INFORMATION BasicLimitInformation; IO_COUNTERS IoInfo; SIZE_T ProcessMemoryLimit; SIZE_T JobMemoryLimit; SIZE_T PeakProcessMemoryUsed; SIZE_T PeakJobMemoryUsed; };
struct JOBOBJECT_BASIC_ACCOUNTING_INFORMATION { LARGE_INTEGER TotalUserTime; LARGE_INTEGER TotalKernelTime; LARGE_INTEGER ThisPeriodTotalUserTime; LARGE_INTEGER ThisPeriodTotalKernelTime; DWORD TotalPageFaultCount; DWORD TotalProcesses; DWORD ActiveProcesses; DWORD TotalTerminatedProcesses; };
struct JOBOBJECT_BASIC_PROCESS_ID_LIST { DWORD NumberOfAssignedProcesses; DWORD NumberOfProcessIdsInList; ULONG_PTR ProcessIdList[1]; };
struct JOBOBJECT_ASSOCIATE_COMPLETION_PORT { PVOID CompletionKey; HANDLE CompletionPort; };
struct JOBOBJECT_BASIC_UI_RESTRICTIONS { DWORD UIRestrictionsClass; };
struct COMMTIMEOUTS { DWORD ReadIntervalTimeout; DWORD ReadTotalTimeoutMultiplier; DWORD ReadTotalTimeoutConstant; DWORD WriteTotalTimeoutMultiplier; DWORD WriteTotalTimeoutConstant; };
struct COMSTAT { DWORD fCtsHold : 1; DWORD fDsrHold : 1; DWORD fRlsdHold : 1; DWORD fXoffHold : 1; DWORD fXoffSent : 1; DWORD fEof : 1; DWORD fTxim : 1; DWORD fReserved : 25; DWORD cbInQue; DWORD cbOutQue; };
struct DCB { DWORD DCBlength; DWORD BaudRate; DWORD fBinary : 1; DWORD fParity : 1; DWORD fOutxCtsFlow : 1; DWORD fOutxDsrFlow : 1; DWORD fDtrControl : 2; DWORD fDsrSensitivity : 1; DWORD fTXContinueOnXoff : 1; DWORD fOutX : 1; DWORD fInX : 1; DWORD fErrorChar : 1; DWORD fNull : 1; DWORD fRtsControl : 2; DWORD fAbortOnError : 1; DWORD fDummy2 : 17; WORD wReserved; WORD XonLim; WORD XoffLim; BYTE ByteSize; BYTE Parity; BYTE StopBits; char XonChar; char XoffChar; char ErrorChar; char EofChar; char EvtChar; WORD wReserved1; };
struct CONSOLE_SCREEN_BUFFER_INFO { COORD dwSize; COORD dwCursorPosition; WORD wAttributes; SMALL_RECT srWindow; COORD dwMaximumWindowSize; };
struct CONSOLE_CURSOR_INFO { DWORD dwSize; BOOL bVisible; };
struct COORD { SHORT X; SHORT Y; };
struct SMALL_RECT { SHORT Left; SHORT Top; SHORT Right; SHORT Bottom; };
struct CHAR_INFO { union { WCHAR UnicodeChar; CHAR AsciiChar; } Char; WORD Attributes; };
struct KEY_EVENT_RECORD { BOOL bKeyDown; WORD wRepeatCount; WORD wVirtualKeyCode; WORD wVirtualScanCode; union { WCHAR UnicodeChar; CHAR AsciiChar; } uChar; DWORD dwControlKeyState; };
struct MOUSE_EVENT_RECORD { COORD dwMousePosition; DWORD dwButtonState; DWORD dwControlKeyState; DWORD dwEventFlags; };
struct INPUT_RECORD { WORD EventType; union { KEY_EVENT_RECORD KeyEvent; MOUSE_EVENT_RECORD MouseEvent; WINDOW_BUFFER_SIZE_RECORD WindowBufferSizeEvent; MENU_EVENT_RECORD MenuEvent; FOCUS_EVENT_RECORD FocusEvent; } Event; };
struct DEBUG_EVENT { DWORD dwDebugEventCode; DWORD dwProcessId; DWORD dwThreadId; union { EXCEPTION_DEBUG_INFO Exception; CREATE_THREAD_DEBUG_INFO CreateThread; CREATE_PROCESS_DEBUG_INFO CreateProcessInfo; EXIT_THREAD_DEBUG_INFO ExitThread; EXIT_PROCESS_DEBUG_INFO ExitProcess; LOAD_DLL_DEBUG_INFO LoadDll; UNLOAD_DLL_DEBUG_INFO UnloadDll; OUTPUT_DEBUG_STRING_INFO DebugString; RIP_INFO RipInfo; } u; };
struct EXCEPTION_DEBUG_INFO { EXCEPTION_RECORD ExceptionRecord; DWORD dwFirstChance; };
struct CREATE_THREAD_DEBUG_INFO { HANDLE hThread; LPVOID lpThreadLocalBase; LPTHREAD_START_ROUTINE lpStartAddress; };
struct CREATE_PROCESS_DEBUG_INFO { HANDLE hFile; HANDLE hProcess; HANDLE hThread; LPVOID lpBaseOfImage; DWORD dwDebugInfoFileOffset; DWORD nDebugInfoSize; LPVOID lpThreadLocalBase; LPTHREAD_START_ROUTINE lpStartAddress; LPVOID lpImageName; WORD fUnicode; };
struct LOAD_DLL_DEBUG_INFO { HANDLE hFile; LPVOID lpBaseOfDll; DWORD dwDebugInfoFileOffset; DWORD nDebugInfoSize; LPVOID lpImageName; WORD fUnicode; };
struct OUTPUT_DEBUG_STRING_INFO { LPSTR lpDebugStringData; WORD fUnicode; WORD nDebugStringLength; };
struct FILE_NOTIFY_INFORMATION { OFFSET(FILE_NOTIFY_INFORMATION) NextEntryOffset; DWORD Action; DWORD FileNameLength; WCHAR FileName[1]; };
struct FILE_BASIC_INFO { filetime_t CreationTime; filetime_t LastAccessTime; filetime_t LastWriteTime; filetime_t ChangeTime; FILE_ATTRIBUTES FileAttributes; };
struct FILE_STANDARD_INFO { LARGE_INTEGER AllocationSize; LARGE_INTEGER EndOfFile; DWORD NumberOfLinks; BOOLEAN DeletePending; BOOLEAN Directory; };
struct FILE_NAME_INFO { DWORD FileNameLength; WCHAR FileName[1]; };
struct FILE_RENAME_INFO { union { BOOLEAN ReplaceIfExists; DWORD Flags; }; HANDLE RootDirectory; DWORD FileNameLength; WCHAR FileName[1]; };
struct FILE_DISPOSITION_INFO { BOOLEAN DeleteFileA; };
struct FILE_ID_INFO { ULONGLONG VolumeSerialNumber; FILE_ID_128 FileId; };
struct FILE_ID_BOTH_DIR_INFO { OFFSET(FILE_ID_BOTH_DIR_INFO) NextEntryOffset; DWORD FileIndex; filetime_t CreationTime; filetime_t LastAccessTime; filetime_t LastWriteTime; filetime_t ChangeTime; LARGE_INTEGER EndOfFile; LARGE_INTEGER AllocationSize; FILE_ATTRIBUTES FileAttributes; DWORD FileNameLength; DWORD EaSize; CCHAR ShortNameLength; WCHAR ShortName[12]; LARGE_INTEGER FileId; WCHAR FileName[1]; };
struct FILE_STREAM_INFO { OFFSET(FILE_STREAM_INFO) NextEntryOffset; DWORD StreamNameLength; LARGE_INTEGER StreamSize; LARGE_INTEGER StreamAllocationSize; WCHAR StreamName[1]; };
struct REPARSE_GUID_DATA_BUFFER { IO_REPARSE_TAG ReparseTag; WORD ReparseDataLength; WORD Reserved; GUID ReparseGuid; struct { BYTE DataBuffer[1]; } GenericReparseBuffer; };
struct SYSTEM_POWER_STATUS { BYTE ACLineStatus; BYTE BatteryFlag; BYTE BatteryLifePercent; BYTE SystemStatusFlag; DWORD BatteryLifeTime; DWORD BatteryFullLifeTime; };
struct ACTCTXW { ULONG cbSize; DWORD dwFlags; LPCWSTR lpSource; USHORT wProcessorArchitecture; LANGID wLangId; LPCWSTR lpAssemblyDirectory; LPCWSTR lpResourceName; LPCWSTR lpApplicationName; HMODULE hModule; };
struct ACTCTX_SECTION_KEYED_DATA { ULONG cbSize; ULONG ulDataFormatVersion; PVOID lpData; ULONG ulLength; PVOID lpSectionGlobalData; ULONG ulSectionGlobalDataLength; PVOID lpSectionBase; ULONG ulSectionTotalLength; HANDLE hActCtx; ULONG ulAssemblyRosterIndex; ULONG ulFlags; ACTCTX_SECTION_KEYED_DATA_ASSEMBLY_METADATA AssemblyMetadata; };
struct REASON_CONTEXT { ULONG Version; DWORD Flags; union { struct { HMODULE LocalizedReasonModule; ULONG LocalizedReasonId; ULONG ReasonStringCount; LPWSTR *ReasonStrings; } Detailed; LPWSTR SimpleReasonString; } Reason; };
struct EVENTLOGRECORD { DWORD Length; DWORD Reserved; DWORD RecordNumber; DWORD TimeGenerated; DWORD TimeWritten; DWORD EventID; WORD EventType; WORD NumStrings; WORD EventCategory; WORD ReservedFlags; DWORD ClosingRecordNumber; OFFSET(WCHAR[]) StringOffset; DWORD UserSidLength; OFFSET(SID) UserSidOffset; DWORD DataLength; OFFSET(BYTE[DataLength]) DataOffset; };
struct PROCESS_HEAP_ENTRY { PVOID lpData; DWORD cbData; BYTE cbOverhead; BYTE iRegionIndex; WORD wFlags; union { struct { HANDLE hMem; DWORD dwReserved[3]; } Block; struct { DWORD dwCommittedSize; DWORD dwUnCommittedSize; LPVOID lpFirstBlock; LPVOID lpLastBlock; } Region; }; };
struct SYSTEM_LOGICAL_PROCESSOR_INFORMATION { ULONG_PTR ProcessorMask; LOGICAL_PROCESSOR_RELATIONSHIP Relationship; union { struct { BYTE Flags; } ProcessorCore; struct { DWORD NodeNumber; } NumaNode; CACHE_DESCRIPTOR Cache; ULONGLONG Reserved[2]; }; };
struct SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX { LOGICAL_PROCESSOR_RELATIONSHIP Relationship; DWORD Size; union { PROCESSOR_RELATIONSHIP Processor; NUMA_NODE_RELATIONSHIP NumaNode; CACHE_RELATIONSHIP Cache; GROUP_RELATIONSHIP Group; SHARED_COMPUTE_UNIT_RELATIONSHIP SharedComputeUnit; }; };
struct CACHE_DESCRIPTOR { BYTE Level; BYTE Associativity; WORD LineSize; DWORD Size; PROCESSOR_CACHE_TYPE Type; };
struct WIN32_STREAM_ID { DWORD dwStreamId; DWORD dwStreamAttributes; LARGE_INTEGER Size; DWORD dwStreamNameSize; WCHAR cStreamName[1]; };
struct OFSTRUCT { BYTE cBytes; BYTE fFixedDisk; WORD nErrCode; WORD Reserved1; WORD Reserved2; CHAR szPathName[128]; };
struct CPINFO { UINT MaxCharSize; BYTE DefaultChar[2]; BYTE LeadByte[12]; };
struct CPINFOEXW { UINT MaxCharSize; BYTE DefaultChar[2]; BYTE LeadByte[12]; WCHAR UnicodeDefaultChar; UINT CodePage; WCHAR CodePageName[260]; };
struct NLSVERSIONINFOEX { DWORD dwNLSVersionInfoSize; DWORD dwNLSVersion; DWORD dwDefinedVersion; DWORD dwEffectiveId; GUID guidCustomVersion; };
typedef RTL_BARRIER SYNCHRONIZATION_BARRIER;
struct RTL_BARRIER { DWORD Reserved1; DWORD Reserved2; ULONG_PTR Reserved3[2]; DWORD Reserved4; DWORD Reserved5; };
struct PROCESS_MITIGATION_DEP_POLICY { union { DWORD Flags; struct { DWORD Enable : 1; DWORD DisableAtlThunkEmulation : 1; DWORD ReservedFlags : 30; }; }; BOOLEAN Permanent; };
struct PROCESS_MITIGATION_ASLR_POLICY { union { DWORD Flags; struct { DWORD EnableBottomUpRandomization : 1; DWORD EnableForceRelocateImages : 1; DWORD EnableHighEntropy : 1; DWORD DisallowStrippedImages : 1; DWORD ReservedFlags : 28; }; }; };
struct PROCESS_MITIGATION_DYNAMIC_CODE_POLICY { union { DWORD Flags; struct { DWORD ProhibitDynamicCode : 1; DWORD AllowThreadOptOut : 1; DWORD AllowRemoteDowngrade : 1; DWORD AuditProhibitDynamicCode : 1; DWORD ReservedFlags : 28; }; }; };
struct PROCESS_MITIGATION_CONTROL_FLOW_GUARD_POLICY { union { DWORD Flags; struct { DWORD EnableControlFlowGuard : 1; DWORD EnableExportSuppression : 1; DWORD StrictMode : 1; DWORD EnableXfg : 1; DWORD EnableXfgAuditMode : 1; DWORD ReservedFlags : 27; }; }; };
struct PROCESS_MITIGATION_BINARY_SIGNATURE_POLICY { union { DWORD Flags; struct { DWORD MicrosoftSignedOnly : 1; DWORD StoreSignedOnly : 1; DWORD MitigationOptIn : 1; DWORD AuditMicrosoftSignedOnly : 1; DWORD AuditStoreSignedOnly : 1; DWORD ReservedFlags : 27; }; }; };
struct PROCESS_MITIGATION_IMAGE_LOAD_POLICY { union { DWORD Flags; struct { DWORD NoRemoteImages : 1; DWORD NoLowMandatoryLabelImages : 1; DWORD PreferSystem32Images : 1; DWORD AuditNoRemoteImages : 1; DWORD AuditNoLowMandatoryLabelImages : 1; DWORD ReservedFlags : 27; }; }; };
struct CFG_CALL_TARGET_INFO { ULONG_PTR Offset; ULONG_PTR Flags; };
struct APP_MEMORY_INFORMATION { ULONG64 AvailableCommit; ULONG64 PrivateCommitUsage; ULONG64 PeakPrivateCommitUsage; ULONG64 TotalCommitUsage; };
struct ENCLAVE_CREATE_INFO_VBS { DWORD Flags; BYTE OwnerID[32]; };
struct QUOTA_LIMITS { SIZE_T PagedPoolLimit; SIZE_T NonPagedPoolLimit; SIZE_T MinimumWorkingSetSize; SIZE_T MaximumWorkingSetSize; SIZE_T PagefileLimit; LARGE_INTEGER TimeLimit; };
typedef OSVERSIONINFOEXW RTL_OSVERSIONINFOEXW;
struct DISK_GEOMETRY { LARGE_INTEGER Cylinders; MEDIA_TYPE MediaType; DWORD TracksPerCylinder; DWORD SectorsPerTrack; DWORD BytesPerSector; };
struct DISK_GEOMETRY_EX { DISK_GEOMETRY Geometry; LARGE_INTEGER DiskSize; BYTE Data[1]; };
struct PARTITION_INFORMATION { LARGE_INTEGER StartingOffset; LARGE_INTEGER PartitionLength; DWORD HiddenSectors; DWORD PartitionNumber; BYTE PartitionType; BOOLEAN BootIndicator; BOOLEAN RecognizedPartition; BOOLEAN RewritePartition; };
struct PARTITION_INFORMATION_EX { PARTITION_STYLE PartitionStyle; LARGE_INTEGER StartingOffset; LARGE_INTEGER PartitionLength; DWORD PartitionNumber; BOOLEAN RewritePartition; BOOLEAN IsServicePartition; union { PARTITION_INFORMATION_MBR Mbr; PARTITION_INFORMATION_GPT Gpt; }; };
struct DRIVE_LAYOUT_INFORMATION_EX { DWORD PartitionStyle; DWORD PartitionCount; union { DRIVE_LAYOUT_INFORMATION_MBR Mbr; DRIVE_LAYOUT_INFORMATION_GPT Gpt; }; PARTITION_INFORMATION_EX PartitionEntry[1]; };
struct GET_LENGTH_INFORMATION { LARGE_INTEGER Length; };
struct STORAGE_DEVICE_DESCRIPTOR { DWORD Version; DWORD Size; BYTE DeviceType; BYTE DeviceTypeModifier; BOOLEAN RemovableMedia; BOOLEAN CommandQueueing; OFFSET(char[]) VendorIdOffset; OFFSET(char[]) ProductIdOffset; OFFSET(char[]) ProductRevisionOffset; OFFSET(char[]) SerialNumberOffset; STORAGE_BUS_TYPE BusType; DWORD RawPropertiesLength; BYTE RawDeviceProperties[1]; };
struct STORAGE_PROPERTY_QUERY { STORAGE_PROPERTY_ID PropertyId; STORAGE_QUERY_TYPE QueryType; BYTE AdditionalParameters[1]; };
struct STORAGE_DEVICE_NUMBER { DWORD DeviceType; DWORD DeviceNumber; DWORD PartitionNumber; };
struct VOLUME_DISK_EXTENTS { DWORD NumberOfDiskExtents; DISK_EXTENT Extents[1]; };
struct NTFS_VOLUME_DATA_BUFFER { LARGE_INTEGER VolumeSerialNumber; LARGE_INTEGER NumberSectors; LARGE_INTEGER TotalClusters; LARGE_INTEGER FreeClusters; LARGE_INTEGER TotalReserved; DWORD BytesPerSector; DWORD BytesPerCluster; DWORD BytesPerFileRecordSegment; DWORD ClustersPerFileRecordSegment; LARGE_INTEGER MftValidDataLength; LARGE_INTEGER MftStartLcn; LARGE_INTEGER Mft2StartLcn; LARGE_INTEGER MftZoneStart; LARGE_INTEGER MftZoneEnd; };
struct USN_JOURNAL_DATA_V0 { DWORDLONG UsnJournalID; USN FirstUsn; USN NextUsn; USN LowestValidUsn; USN MaxUsn; DWORDLONG MaximumSize; DWORDLONG AllocationDelta; };
struct USN_RECORD_V2 { DWORD RecordLength; WORD MajorVersion; WORD MinorVersion; DWORDLONG FileReferenceNumber; DWORDLONG ParentFileReferenceNumber; USN Usn; LARGE_INTEGER TimeStamp; DWORD Reason; DWORD SourceInfo; DWORD SecurityId; FILE_ATTRIBUTES FileAttributes; WORD FileNameLength; WORD FileNameOffset; WCHAR FileName[1]; };
struct USN_RECORD_V3 { DWORD RecordLength; WORD MajorVersion; WORD MinorVersion; FILE_ID_128 FileReferenceNumber; FILE_ID_128 ParentFileReferenceNumber; USN Usn; LARGE_INTEGER TimeStamp; DWORD Reason; DWORD SourceInfo; DWORD SecurityId; FILE_ATTRIBUTES FileAttributes; WORD FileNameLength; WORD FileNameOffset; WCHAR FileName[1]; };
struct POINT { LONG x; LONG y; };
struct SIZE { LONG cx; LONG cy; };
struct RECT { LONG left; LONG top; LONG right; LONG bottom; };
struct POINTS { SHORT x; SHORT y; };
struct MSG { HWND hwnd; WINDOW_MESSAGE message; WPARAM wParam; LPARAM lParam; DWORD time; POINT pt; };
struct WNDCLASSA { CLASS_STYLE style; WNDPROC lpfnWndProc; int32_t cbClsExtra; int32_t cbWndExtra; HINSTANCE hInstance; HICON hIcon; HCURSOR hCursor; HBRUSH hbrBackground; LPCSTR lpszMenuName; LPCSTR lpszClassName; };
struct WNDCLASSW { CLASS_STYLE style; WNDPROC lpfnWndProc; int32_t cbClsExtra; int32_t cbWndExtra; HINSTANCE hInstance; HICON hIcon; HCURSOR hCursor; HBRUSH hbrBackground; LPCWSTR lpszMenuName; LPCWSTR lpszClassName; };
struct WNDCLASSEXA { UINT cbSize; CLASS_STYLE style; WNDPROC lpfnWndProc; int32_t cbClsExtra; int32_t cbWndExtra; HINSTANCE hInstance; HICON hIcon; HCURSOR hCursor; HBRUSH hbrBackground; LPCSTR lpszMenuName; LPCSTR lpszClassName; HICON hIconSm; };
struct WNDCLASSEXW { UINT cbSize; CLASS_STYLE style; WNDPROC lpfnWndProc; int32_t cbClsExtra; int32_t cbWndExtra; HINSTANCE hInstance; HICON hIcon; HCURSOR hCursor; HBRUSH hbrBackground; LPCWSTR lpszMenuName; LPCWSTR lpszClassName; HICON hIconSm; };
struct LOGFONTA { LONG lfHeight; LONG lfWidth; LONG lfEscapement; LONG lfOrientation; LONG lfWeight; BYTE lfItalic; BYTE lfUnderline; BYTE lfStrikeOut; BYTE lfCharSet; BYTE lfOutPrecision; BYTE lfClipPrecision; BYTE lfQuality; BYTE lfPitchAndFamily; CHAR lfFaceName[32]; };
struct LOGFONTW { LONG lfHeight; LONG lfWidth; LONG lfEscapement; LONG lfOrientation; LONG lfWeight; BYTE lfItalic; BYTE lfUnderline; BYTE lfStrikeOut; BYTE lfCharSet; BYTE lfOutPrecision; BYTE lfClipPrecision; BYTE lfQuality; BYTE lfPitchAndFamily; WCHAR lfFaceName[32]; };
struct LOGPEN { UINT lopnStyle; POINT lopnWidth; COLORREF lopnColor; };
struct LOGBRUSH { UINT lbStyle; COLORREF lbColor; ULONG_PTR lbHatch; };
struct BITMAP { LONG bmType; LONG bmWidth; LONG bmHeight; LONG bmWidthBytes; WORD bmPlanes; WORD bmBitsPixel; LPVOID bmBits; };
#pragma pack(push, 2)
struct BITMAPFILEHEADER { char bfType[2]; DWORD bfSize; WORD bfReserved1; WORD bfReserved2; FILEOFFSET bfOffBits; };
#pragma pack(pop)
struct BITMAPINFOHEADER { DWORD biSize; LONG biWidth; LONG biHeight; WORD biPlanes; WORD biBitCount; BITMAP_COMPRESSION biCompression; DWORD biSizeImage; LONG biXPelsPerMeter; LONG biYPelsPerMeter; DWORD biClrUsed; DWORD biClrImportant; };
struct BITMAPINFO { BITMAPINFOHEADER bmiHeader; RGBQUAD bmiColors[1]; };
struct BITMAPCOREHEADER { DWORD bcSize; WORD bcWidth; WORD bcHeight; WORD bcPlanes; WORD bcBitCount; };
struct BITMAPV4HEADER { DWORD bV4Size; LONG bV4Width; LONG bV4Height; WORD bV4Planes; WORD bV4BitCount; BITMAP_COMPRESSION bV4V4Compression; DWORD bV4SizeImage; LONG bV4XPelsPerMeter; LONG bV4YPelsPerMeter; DWORD bV4ClrUsed; DWORD bV4ClrImportant; DWORD bV4RedMask; DWORD bV4GreenMask; DWORD bV4BlueMask; DWORD bV4AlphaMask; DWORD bV4CSType; CIEXYZTRIPLE bV4Endpoints; DWORD bV4GammaRed; DWORD bV4GammaGreen; DWORD bV4GammaBlue; };
struct BITMAPV5HEADER { DWORD bV5Size; LONG bV5Width; LONG bV5Height; WORD bV5Planes; WORD bV5BitCount; BITMAP_COMPRESSION bV5Compression; DWORD bV5SizeImage; LONG bV5XPelsPerMeter; LONG bV5YPelsPerMeter; DWORD bV5ClrUsed; DWORD bV5ClrImportant; DWORD bV5RedMask; DWORD bV5GreenMask; DWORD bV5BlueMask; DWORD bV5AlphaMask; DWORD bV5CSType; CIEXYZTRIPLE bV5Endpoints; DWORD bV5GammaRed; DWORD bV5GammaGreen; DWORD bV5GammaBlue; DWORD bV5Intent; DWORD bV5ProfileData; DWORD bV5ProfileSize; DWORD bV5Reserved; };
struct RGBQUAD { BYTE rgbBlue; BYTE rgbGreen; BYTE rgbRed; BYTE rgbReserved; };
struct RGBTRIPLE { BYTE rgbtBlue; BYTE rgbtGreen; BYTE rgbtRed; };
struct DIBSECTION { BITMAP dsBm; BITMAPINFOHEADER dsBmih; DWORD dsBitfields[3]; HANDLE dshSection; DWORD dsOffset; };
struct CIEXYZTRIPLE { CIEXYZ ciexyzRed; CIEXYZ ciexyzGreen; CIEXYZ ciexyzBlue; };
struct CREATESTRUCTA { LPVOID lpCreateParams; HINSTANCE hInstance; HMENU hMenu; HWND hwndParent; int32_t cy; int32_t cx; int32_t y; int32_t x; WINDOW_STYLE style; LPCSTR lpszName; LPCSTR lpszClass; WINDOW_EX_STYLE dwExStyle; };
struct CREATESTRUCTW { LPVOID lpCreateParams; HINSTANCE hInstance; HMENU hMenu; HWND hwndParent; int32_t cy; int32_t cx; int32_t y; int32_t x; WINDOW_STYLE style; LPCWSTR lpszName; LPCWSTR lpszClass; WINDOW_EX_STYLE dwExStyle; };
#pragma pack(push, 2)
struct DLGTEMPLATE { WINDOW_STYLE style; WINDOW_EX_STYLE dwExtendedStyle; WORD cdit; int16_t x; int16_t y; int16_t cx; int16_t cy; };
#pragma pack(pop)
#pragma pack(push, 2)
struct DLGITEMTEMPLATE { WINDOW_STYLE style; WINDOW_EX_STYLE dwExtendedStyle; int16_t x; int16_t y; int16_t cx; int16_t cy; WORD id; };
#pragma pack(pop)
struct PAINTSTRUCT { HDC hdc; BOOL fErase; RECT rcPaint; BOOL fRestore; BOOL fIncUpdate; BYTE rgbReserved[32]; };
struct WINDOWPOS { HWND hwnd; HWND hwndInsertAfter; int32_t x; int32_t y; int32_t cx; int32_t cy; UINT flags; };
struct WINDOWPLACEMENT { UINT length; UINT flags; UINT showCmd; POINT ptMinPosition; POINT ptMaxPosition; RECT rcNormalPosition; };
struct WINDOWINFO { DWORD cbSize; RECT rcWindow; RECT rcClient; WINDOW_STYLE dwStyle; WINDOW_EX_STYLE dwExStyle; DWORD dwWindowStatus; UINT cxWindowBorders; UINT cyWindowBorders; ATOM atomWindowType; WORD wCreatorVersion; };
struct MINMAXINFO { POINT ptReserved; POINT ptMaxSize; POINT ptMaxPosition; POINT ptMinTrackSize; POINT ptMaxTrackSize; };
struct NCCALCSIZE_PARAMS { RECT rgrc[3]; struct WINDOWPOS *lppos; };
struct MENUITEMINFOA { UINT cbSize; UINT fMask; UINT fType; UINT fState; UINT wID; HMENU hSubMenu; HBITMAP hbmpChecked; HBITMAP hbmpUnchecked; ULONG_PTR dwItemData; LPSTR dwTypeData; UINT cch; HBITMAP hbmpItem; };
struct MENUITEMINFOW { UINT cbSize; UINT fMask; UINT fType; UINT fState; UINT wID; HMENU hSubMenu; HBITMAP hbmpChecked; HBITMAP hbmpUnchecked; ULONG_PTR dwItemData; LPWSTR dwTypeData; UINT cch; HBITMAP hbmpItem; };
struct ACCEL { BYTE fVirt; WORD key; WORD cmd; };
struct CURSORINFO { DWORD cbSize; DWORD flags; HCURSOR hCursor; POINT ptScreenPos; };
struct ICONINFO { BOOL fIcon; DWORD xHotspot; DWORD yHotspot; HBITMAP hbmMask; HBITMAP hbmColor; };
struct ICONINFOEXW { DWORD cbSize; BOOL fIcon; DWORD xHotspot; DWORD yHotspot; HBITMAP hbmMask; HBITMAP hbmColor; WORD wResID; WCHAR szModName[260]; WCHAR szResName[260]; };
struct KBDLLHOOKSTRUCT { DWORD vkCode; DWORD scanCode; DWORD flags; DWORD time; ULONG_PTR dwExtraInfo; };
struct MSLLHOOKSTRUCT { POINT pt; DWORD mouseData; DWORD flags; DWORD time; ULONG_PTR dwExtraInfo; };
struct CWPSTRUCT { LPARAM lParam; WPARAM wParam; WINDOW_MESSAGE message; HWND hwnd; };
struct CWPRETSTRUCT { LRESULT lResult; LPARAM lParam; WPARAM wParam; WINDOW_MESSAGE message; HWND hwnd; };
struct CBT_CREATEWNDW { struct CREATESTRUCTW *lpcs; HWND hwndInsertAfter; };
struct MOUSEHOOKSTRUCT { POINT pt; HWND hwnd; UINT wHitTestCode; ULONG_PTR dwExtraInfo; };
struct EVENTMSG { WINDOW_MESSAGE message; UINT paramL; UINT paramH; DWORD time; HWND hwnd; };
struct INPUT { DWORD type; union { MOUSEINPUT mi; KEYBDINPUT ki; HARDWAREINPUT hi; }; };
struct KEYBDINPUT { WORD wVk; WORD wScan; DWORD dwFlags; DWORD time; ULONG_PTR dwExtraInfo; };
struct MOUSEINPUT { LONG dx; LONG dy; DWORD mouseData; DWORD dwFlags; DWORD time; ULONG_PTR dwExtraInfo; };
struct HARDWAREINPUT { DWORD uMsg; WORD wParamL; WORD wParamH; };
struct RAWINPUT { RAWINPUTHEADER header; union { RAWMOUSE mouse; RAWKEYBOARD keyboard; RAWHID hid; } data; };
struct RAWINPUTDEVICE { USHORT usUsagePage; USHORT usUsage; DWORD dwFlags; HWND hwndTarget; };
struct RAWINPUTHEADER { DWORD dwType; DWORD dwSize; HANDLE hDevice; WPARAM wParam; };
struct RAWKEYBOARD { USHORT MakeCode; USHORT Flags; USHORT Reserved; USHORT VKey; UINT Message; ULONG ExtraInformation; };
struct RAWMOUSE { USHORT usFlags; union { ULONG ulButtons; struct { USHORT usButtonFlags; USHORT usButtonData; }; }; ULONG ulRawButtons; LONG lLastX; LONG lLastY; ULONG ulExtraInformation; };
struct RID_DEVICE_INFO { DWORD cbSize; DWORD dwType; union { RID_DEVICE_INFO_MOUSE mouse; RID_DEVICE_INFO_KEYBOARD keyboard; RID_DEVICE_INFO_HID hid; }; };
struct COPYDATASTRUCT { ULONG_PTR dwData; DWORD cbData; PVOID lpData; };
struct DRAWITEMSTRUCT { UINT CtlType; UINT CtlID; UINT itemID; UINT itemAction; UINT itemState; HWND hwndItem; HDC hDC; RECT rcItem; ULONG_PTR itemData; };
struct MEASUREITEMSTRUCT { UINT CtlType; UINT CtlID; UINT itemID; UINT itemWidth; UINT itemHeight; ULONG_PTR itemData; };
struct NMHDR { HWND hwndFrom; UINT_PTR idFrom; UINT code; };
struct SCROLLINFO { UINT cbSize; UINT fMask; int32_t nMin; int32_t nMax; UINT nPage; int32_t nPos; int32_t nTrackPos; };
struct TRACKMOUSEEVENT { DWORD cbSize; DWORD dwFlags; HWND hwndTrack; DWORD dwHoverTime; };
struct MONITORINFO { DWORD cbSize; RECT rcMonitor; RECT rcWork; DWORD dwFlags; };
struct MONITORINFOEXW { MONITORINFO; WCHAR szDevice[32]; };
struct DEVMODEW { WCHAR dmDeviceName[32]; WORD dmSpecVersion; WORD dmDriverVersion; WORD dmSize; WORD dmDriverExtra; DWORD dmFields; union { struct { int16_t dmOrientation; int16_t dmPaperSize; int16_t dmPaperLength; int16_t dmPaperWidth; int16_t dmScale; int16_t dmCopies; int16_t dmDefaultSource; int16_t dmPrintQuality; }; struct { POINTL dmPosition; DWORD dmDisplayOrientation; DWORD dmDisplayFixedOutput; }; }; int16_t dmColor; int16_t dmDuplex; int16_t dmYResolution; int16_t dmTTOption; int16_t dmCollate; WCHAR dmFormName[32]; WORD dmLogPixels; DWORD dmBitsPerPel; DWORD dmPelsWidth; DWORD dmPelsHeight; union { DWORD dmDisplayFlags; DWORD dmNup; }; DWORD dmDisplayFrequency; DWORD dmICMMethod; DWORD dmICMIntent; DWORD dmMediaType; DWORD dmDitherType; DWORD dmReserved1; DWORD dmReserved2; DWORD dmPanningWidth; DWORD dmPanningHeight; };
struct DISPLAY_DEVICEW { DWORD cb; WCHAR DeviceName[32]; WCHAR DeviceString[128]; DWORD StateFlags; WCHAR DeviceID[128]; WCHAR DeviceKey[128]; };
struct TEXTMETRICA { LONG tmHeight; LONG tmAscent; LONG tmDescent; LONG tmInternalLeading; LONG tmExternalLeading; LONG tmAveCharWidth; LONG tmMaxCharWidth; LONG tmWeight; LONG tmOverhang; LONG tmDigitizedAspectX; LONG tmDigitizedAspectY; BYTE tmFirstChar; BYTE tmLastChar; BYTE tmDefaultChar; BYTE tmBreakChar; BYTE tmItalic; BYTE tmUnderlined; BYTE tmStruckOut; BYTE tmPitchAndFamily; BYTE tmCharSet; };
struct TEXTMETRICW { LONG tmHeight; LONG tmAscent; LONG tmDescent; LONG tmInternalLeading; LONG tmExternalLeading; LONG tmAveCharWidth; LONG tmMaxCharWidth; LONG tmWeight; LONG tmOverhang; LONG tmDigitizedAspectX; LONG tmDigitizedAspectY; WCHAR tmFirstChar; WCHAR tmLastChar; WCHAR tmDefaultChar; WCHAR tmBreakChar; BYTE tmItalic; BYTE tmUnderlined; BYTE tmStruckOut; BYTE tmPitchAndFamily; BYTE tmCharSet; };
struct NONCLIENTMETRICSW { UINT cbSize; int32_t iBorderWidth; int32_t iScrollWidth; int32_t iScrollHeight; int32_t iCaptionWidth; int32_t iCaptionHeight; LOGFONTW lfCaptionFont; int32_t iSmCaptionWidth; int32_t iSmCaptionHeight; LOGFONTW lfSmCaptionFont; int32_t iMenuWidth; int32_t iMenuHeight; LOGFONTW lfMenuFont; LOGFONTW lfStatusFont; LOGFONTW lfMessageFont; int32_t iPaddedBorderWidth; };
struct MSGBOXPARAMSW { UINT cbSize; HWND hwndOwner; HINSTANCE hInstance; LPCWSTR lpszText; LPCWSTR lpszCaption; DWORD dwStyle; LPCWSTR lpszIcon; DWORD_PTR dwContextHelpId; MSGBOXCALLBACK lpfnMsgBoxCallback; DWORD dwLanguageId; };
struct PIXELFORMATDESCRIPTOR { WORD nSize; WORD nVersion; DWORD dwFlags; BYTE iPixelType; BYTE cColorBits; BYTE cRedBits; BYTE cRedShift; BYTE cGreenBits; BYTE cGreenShift; BYTE cBlueBits; BYTE cBlueShift; BYTE cAlphaBits; BYTE cAlphaShift; BYTE cAccumBits; BYTE cAccumRedBits; BYTE cAccumGreenBits; BYTE cAccumBlueBits; BYTE cAccumAlphaBits; BYTE cDepthBits; BYTE cStencilBits; BYTE cAuxBuffers; BYTE iLayerType; BYTE bReserved; DWORD dwLayerMask; DWORD dwVisibleMask; DWORD dwDamageMask; };
struct BLENDFUNCTION { BYTE BlendOp; BYTE BlendFlags; BYTE SourceConstantAlpha; BYTE AlphaFormat; };
struct ANIMATIONINFO { UINT cbSize; int32_t iMinAnimate; };
struct GUITHREADINFO { DWORD cbSize; DWORD flags; HWND hwndActive; HWND hwndFocus; HWND hwndCapture; HWND hwndMenuOwner; HWND hwndMoveSize; HWND hwndCaret; RECT rcCaret; };
struct LASTINPUTINFO { UINT cbSize; DWORD dwTime; };
#ifdef _WIN64
struct NOTIFYICONDATAA { DWORD cbSize; HWND hWnd; UINT uID; NOTIFY_ICON_FLAGS uFlags; UINT uCallbackMessage; HICON hIcon; CHAR szTip[128]; DWORD dwState; DWORD dwStateMask; CHAR szInfo[256]; union { UINT uTimeout; UINT uVersion; }; CHAR szInfoTitle[64]; DWORD dwInfoFlags; GUID guidItem; HICON hBalloonIcon; };
#else
#pragma pack(push, 1)
struct NOTIFYICONDATAA { DWORD cbSize; HWND hWnd; UINT uID; NOTIFY_ICON_FLAGS uFlags; UINT uCallbackMessage; HICON hIcon; CHAR szTip[128]; DWORD dwState; DWORD dwStateMask; CHAR szInfo[256]; union { UINT uTimeout; UINT uVersion; }; CHAR szInfoTitle[64]; DWORD dwInfoFlags; GUID guidItem; HICON hBalloonIcon; };
#pragma pack(pop)
#endif
#ifdef _WIN64
struct NOTIFYICONDATAW { DWORD cbSize; HWND hWnd; UINT uID; NOTIFY_ICON_FLAGS uFlags; UINT uCallbackMessage; HICON hIcon; WCHAR szTip[128]; DWORD dwState; DWORD dwStateMask; WCHAR szInfo[256]; union { UINT uTimeout; UINT uVersion; }; WCHAR szInfoTitle[64]; DWORD dwInfoFlags; GUID guidItem; HICON hBalloonIcon; };
#else
#pragma pack(push, 1)
struct NOTIFYICONDATAW { DWORD cbSize; HWND hWnd; UINT uID; NOTIFY_ICON_FLAGS uFlags; UINT uCallbackMessage; HICON hIcon; WCHAR szTip[128]; DWORD dwState; DWORD dwStateMask; WCHAR szInfo[256]; union { UINT uTimeout; UINT uVersion; }; WCHAR szInfoTitle[64]; DWORD dwInfoFlags; GUID guidItem; HICON hBalloonIcon; };
#pragma pack(pop)
#endif
#ifdef _WIN64
struct SHELLEXECUTEINFOA { DWORD cbSize; ULONG fMask; HWND hwnd; LPCSTR lpVerb; LPCSTR lpFile; LPCSTR lpParameters; LPCSTR lpDirectory; int32_t nShow; HINSTANCE hInstApp; void *lpIDList; LPCSTR lpClass; HKEY hkeyClass; DWORD dwHotKey; union { HANDLE hIcon; HANDLE hMonitor; }; HANDLE hProcess; };
#else
#pragma pack(push, 1)
struct SHELLEXECUTEINFOA { DWORD cbSize; ULONG fMask; HWND hwnd; LPCSTR lpVerb; LPCSTR lpFile; LPCSTR lpParameters; LPCSTR lpDirectory; int32_t nShow; HINSTANCE hInstApp; void *lpIDList; LPCSTR lpClass; HKEY hkeyClass; DWORD dwHotKey; union { HANDLE hIcon; HANDLE hMonitor; }; HANDLE hProcess; };
#pragma pack(pop)
#endif
#ifdef _WIN64
struct SHELLEXECUTEINFOW { DWORD cbSize; ULONG fMask; HWND hwnd; LPCWSTR lpVerb; LPCWSTR lpFile; LPCWSTR lpParameters; LPCWSTR lpDirectory; int32_t nShow; HINSTANCE hInstApp; void *lpIDList; LPCWSTR lpClass; HKEY hkeyClass; DWORD dwHotKey; union { HANDLE hIcon; HANDLE hMonitor; }; HANDLE hProcess; };
#else
#pragma pack(push, 1)
struct SHELLEXECUTEINFOW { DWORD cbSize; ULONG fMask; HWND hwnd; LPCWSTR lpVerb; LPCWSTR lpFile; LPCWSTR lpParameters; LPCWSTR lpDirectory; int32_t nShow; HINSTANCE hInstApp; void *lpIDList; LPCWSTR lpClass; HKEY hkeyClass; DWORD dwHotKey; union { HANDLE hIcon; HANDLE hMonitor; }; HANDLE hProcess; };
#pragma pack(pop)
#endif
#ifdef _WIN64
struct SHFILEINFOA { HICON hIcon; int32_t iIcon; DWORD dwAttributes; CHAR szDisplayName[260]; CHAR szTypeName[80]; };
#else
#pragma pack(push, 1)
struct SHFILEINFOA { HICON hIcon; int32_t iIcon; DWORD dwAttributes; CHAR szDisplayName[260]; CHAR szTypeName[80]; };
#pragma pack(pop)
#endif
#ifdef _WIN64
struct SHFILEINFOW { HICON hIcon; int32_t iIcon; DWORD dwAttributes; WCHAR szDisplayName[260]; WCHAR szTypeName[80]; };
#else
#pragma pack(push, 1)
struct SHFILEINFOW { HICON hIcon; int32_t iIcon; DWORD dwAttributes; WCHAR szDisplayName[260]; WCHAR szTypeName[80]; };
#pragma pack(pop)
#endif
#ifdef _WIN64
struct SHFILEOPSTRUCTW { HWND hwnd; UINT wFunc; WCHAR *pFrom; WCHAR *pTo; FILEOP_FLAGS fFlags; BOOL fAnyOperationsAborted; LPVOID hNameMappings; PCWSTR lpszProgressTitle; };
#else
#pragma pack(push, 1)
struct SHFILEOPSTRUCTW { HWND hwnd; UINT wFunc; WCHAR *pFrom; WCHAR *pTo; FILEOP_FLAGS fFlags; BOOL fAnyOperationsAborted; LPVOID hNameMappings; PCWSTR lpszProgressTitle; };
#pragma pack(pop)
#endif
struct BROWSEINFOW { HWND hwndOwner; struct ITEMIDLIST *pidlRoot; LPWSTR pszDisplayName; LPCWSTR lpszTitle; UINT ulFlags; BFFCALLBACK lpfn; LPARAM lParam; int32_t iImage; };
#ifdef _WIN64
struct OPENFILENAMEA { DWORD lStructSize; HWND hwndOwner; HINSTANCE hInstance; LPCSTR lpstrFilter; LPSTR lpstrCustomFilter; DWORD nMaxCustFilter; DWORD nFilterIndex; LPSTR lpstrFile; DWORD nMaxFile; LPSTR lpstrFileTitle; DWORD nMaxFileTitle; LPCSTR lpstrInitialDir; LPCSTR lpstrTitle; DWORD Flags; WORD nFileOffset; WORD nFileExtension; LPCSTR lpstrDefExt; LPARAM lCustData; LPOFNHOOKPROC lpfnHook; LPCSTR lpTemplateName; void *pvReserved; DWORD dwReserved; DWORD FlagsEx; };
#else
#pragma pack(push, 1)
struct OPENFILENAMEA { DWORD lStructSize; HWND hwndOwner; HINSTANCE hInstance; LPCSTR lpstrFilter; LPSTR lpstrCustomFilter; DWORD nMaxCustFilter; DWORD nFilterIndex; LPSTR lpstrFile; DWORD nMaxFile; LPSTR lpstrFileTitle; DWORD nMaxFileTitle; LPCSTR lpstrInitialDir; LPCSTR lpstrTitle; DWORD Flags; WORD nFileOffset; WORD nFileExtension; LPCSTR lpstrDefExt; LPARAM lCustData; LPOFNHOOKPROC lpfnHook; LPCSTR lpTemplateName; void *pvReserved; DWORD dwReserved; DWORD FlagsEx; };
#pragma pack(pop)
#endif
#ifdef _WIN64
struct OPENFILENAMEW { DWORD lStructSize; HWND hwndOwner; HINSTANCE hInstance; LPCWSTR lpstrFilter; LPWSTR lpstrCustomFilter; DWORD nMaxCustFilter; DWORD nFilterIndex; LPWSTR lpstrFile; DWORD nMaxFile; LPWSTR lpstrFileTitle; DWORD nMaxFileTitle; LPCWSTR lpstrInitialDir; LPCWSTR lpstrTitle; DWORD Flags; WORD nFileOffset; WORD nFileExtension; LPCWSTR lpstrDefExt; LPARAM lCustData; LPOFNHOOKPROC lpfnHook; LPCWSTR lpTemplateName; void *pvReserved; DWORD dwReserved; DWORD FlagsEx; };
#else
#pragma pack(push, 1)
struct OPENFILENAMEW { DWORD lStructSize; HWND hwndOwner; HINSTANCE hInstance; LPCWSTR lpstrFilter; LPWSTR lpstrCustomFilter; DWORD nMaxCustFilter; DWORD nFilterIndex; LPWSTR lpstrFile; DWORD nMaxFile; LPWSTR lpstrFileTitle; DWORD nMaxFileTitle; LPCWSTR lpstrInitialDir; LPCWSTR lpstrTitle; DWORD Flags; WORD nFileOffset; WORD nFileExtension; LPCWSTR lpstrDefExt; LPARAM lCustData; LPOFNHOOKPROC lpfnHook; LPCWSTR lpTemplateName; void *pvReserved; DWORD dwReserved; DWORD FlagsEx; };
#pragma pack(pop)
#endif
#ifdef _WIN64
struct CHOOSECOLORW { DWORD lStructSize; HWND hwndOwner; HWND hInstance; COLORREF rgbResult; COLORREF *lpCustColors; DWORD Flags; LPARAM lCustData; LPCCHOOKPROC lpfnHook; LPCWSTR lpTemplateName; };
#else
#pragma pack(push, 1)
struct CHOOSECOLORW { DWORD lStructSize; HWND hwndOwner; HWND hInstance; COLORREF rgbResult; COLORREF *lpCustColors; DWORD Flags; LPARAM lCustData; LPCCHOOKPROC lpfnHook; LPCWSTR lpTemplateName; };
#pragma pack(pop)
#endif
struct ITEMIDLIST { SHITEMID mkid; };
#pragma pack(push, 1)
struct SHITEMID { USHORT cb; BYTE abID[1]; };
#pragma pack(pop)
#pragma pack(push, 1)
struct DROPFILES { DWORD pFiles; POINT pt; BOOL fNC; BOOL fWide; };
#pragma pack(pop)
struct TVITEMW { UINT mask; HTREEITEM hItem; UINT state; UINT stateMask; LPWSTR pszText; int32_t cchTextMax; int32_t iImage; int32_t iSelectedImage; int32_t cChildren; LPARAM lParam; };
struct LVITEMW { UINT mask; int32_t iItem; int32_t iSubItem; UINT state; UINT stateMask; LPWSTR pszText; int32_t cchTextMax; int32_t iImage; LPARAM lParam; int32_t iIndent; int32_t iGroupId; UINT cColumns; uint32_t *puColumns; int32_t *piColFmt; int32_t iGroup; };
struct LVCOLUMNW { UINT mask; int32_t fmt; int32_t cx; LPWSTR pszText; int32_t cchTextMax; int32_t iSubItem; int32_t iImage; int32_t iOrder; int32_t cxMin; int32_t cxDefault; int32_t cxIdeal; };
struct TCITEMW { UINT mask; DWORD dwState; DWORD dwStateMask; LPWSTR pszText; int32_t cchTextMax; int32_t iImage; LPARAM lParam; };
struct INITCOMMONCONTROLSEX { DWORD dwSize; DWORD dwICC; };
struct METAFILEPICT { LONG mm; LONG xExt; LONG yExt; HMETAFILE hMF; };
struct ENHMETAHEADER { DWORD iType; DWORD nSize; RECTL rclBounds; RECTL rclFrame; DWORD dSignature; DWORD nVersion; DWORD nBytes; DWORD nRecords; WORD nHandles; WORD sReserved; DWORD nDescription; DWORD offDescription; DWORD nPalEntries; SIZE szlDevice; SIZE szlMillimeters; DWORD cbPixelFormat; DWORD offPixelFormat; DWORD bOpenGL; SIZE szlMicrometers; };
#pragma pack(push, 2)
struct METAHEADER { WORD mtType; WORD mtHeaderSize; WORD mtVersion; DWORD mtSize; WORD mtNoObjects; DWORD mtMaxRecord; WORD mtNoParameters; };
#pragma pack(pop)
struct KERNINGPAIR { WORD wFirst; WORD wSecond; int32_t iKernAmount; };
struct GLYPHMETRICS { UINT gmBlackBoxX; UINT gmBlackBoxY; POINT gmptGlyphOrigin; int16_t gmCellIncX; int16_t gmCellIncY; };
struct PALETTEENTRY { BYTE peRed; BYTE peGreen; BYTE peBlue; BYTE peFlags; };
struct LOGPALETTE { WORD palVersion; WORD palNumEntries; PALETTEENTRY palPalEntry[1]; };
struct SOCKADDR { ADDRESS_FAMILY_ENUM sa_family; CHAR sa_data[14]; };
struct SOCKADDR_IN { ADDRESS_FAMILY_ENUM sin_family; BE16 sin_port; IN_ADDR sin_addr; CHAR sin_zero[8]; };
typedef sockaddr_in6 SOCKADDR_IN6;
struct sockaddr_in6 { ADDRESS_FAMILY_ENUM sin6_family; BE16 sin6_port; ULONG sin6_flowinfo; IN6_ADDR sin6_addr; union { ULONG sin6_scope_id; SCOPE_ID sin6_scope_struct; }; };
typedef sockaddr_storage SOCKADDR_STORAGE;
struct sockaddr_storage { ADDRESS_FAMILY_ENUM ss_family; CHAR __ss_pad1[6]; int64_t __ss_align; CHAR __ss_pad2[112]; };
union SOCKADDR_INET { SOCKADDR_IN Ipv4; sockaddr_in6 Ipv6; ADDRESS_FAMILY_ENUM si_family; };
struct IN_ADDR { union { struct { UCHAR s_b1; UCHAR s_b2; UCHAR s_b3; UCHAR s_b4; } S_un_b; struct { USHORT s_w1; USHORT s_w2; } S_un_w; ULONG S_addr; } S_un; };
struct IN6_ADDR { union { UCHAR Byte[16]; USHORT Word[8]; } u; };
#ifdef _WIN64
struct WSADATA { WORD wVersion; WORD wHighVersion; uint16_t iMaxSockets; uint16_t iMaxUdpDg; char *lpVendorInfo; char szDescription[257]; char szSystemStatus[129]; };
#else
struct WSADATA { WORD wVersion; WORD wHighVersion; char szDescription[257]; char szSystemStatus[129]; uint16_t iMaxSockets; uint16_t iMaxUdpDg; char *lpVendorInfo; };
#endif
struct WSABUF { ULONG len; CHAR *buf; };
typedef addrinfo ADDRINFOA;
struct addrinfo { ADDRINFO_FLAGS ai_flags; int32_t ai_family; SOCKET_TYPE ai_socktype; int32_t ai_protocol; size_t ai_addrlen; char *ai_canonname; struct SOCKADDR *ai_addr; struct addrinfo *ai_next; };
struct ADDRINFOW { ADDRINFO_FLAGS ai_flags; int32_t ai_family; SOCKET_TYPE ai_socktype; int32_t ai_protocol; size_t ai_addrlen; PWSTR ai_canonname; struct SOCKADDR *ai_addr; struct ADDRINFOW *ai_next; };
struct ADDRINFOEXW { ADDRINFO_FLAGS ai_flags; int32_t ai_family; SOCKET_TYPE ai_socktype; int32_t ai_protocol; size_t ai_addrlen; PWSTR ai_canonname; struct SOCKADDR *ai_addr; void *ai_blob; size_t ai_bloblen; GUID *ai_provider; struct ADDRINFOEXW *ai_next; };
struct HOSTENT { char *h_name; char **h_aliases; int16_t h_addrtype; int16_t h_length; char **h_addr_list; };
#ifdef _WIN64
struct SERVENT { char *s_name; char **s_aliases; char *s_proto; BE16 s_port; };
#else
struct SERVENT { char *s_name; char **s_aliases; BE16 s_port; char *s_proto; };
#endif
struct PROTOENT { char *p_name; char **p_aliases; int16_t p_proto; };
struct TIMEVAL { int32_t tv_sec; int32_t tv_usec; };
struct LINGER { u_short l_onoff; u_short l_linger; };
typedef FD_SET fd_set;
struct FD_SET { u_int fd_count; SOCKET fd_array[64]; };
struct WSAPROTOCOL_INFOA { DWORD dwServiceFlags1; DWORD dwServiceFlags2; DWORD dwServiceFlags3; DWORD dwServiceFlags4; DWORD dwProviderFlags; GUID ProviderId; DWORD dwCatalogEntryId; WSAPROTOCOLCHAIN ProtocolChain; int32_t iVersion; int32_t iAddressFamily; int32_t iMaxSockAddr; int32_t iMinSockAddr; int32_t iSocketType; int32_t iProtocol; int32_t iProtocolMaxOffset; int32_t iNetworkByteOrder; int32_t iSecurityScheme; DWORD dwMessageSize; DWORD dwProviderReserved; CHAR szProtocol[256]; };
struct WSAPROTOCOL_INFOW { DWORD dwServiceFlags1; DWORD dwServiceFlags2; DWORD dwServiceFlags3; DWORD dwServiceFlags4; DWORD dwProviderFlags; GUID ProviderId; DWORD dwCatalogEntryId; WSAPROTOCOLCHAIN ProtocolChain; int32_t iVersion; int32_t iAddressFamily; int32_t iMaxSockAddr; int32_t iMinSockAddr; int32_t iSocketType; int32_t iProtocol; int32_t iProtocolMaxOffset; int32_t iNetworkByteOrder; int32_t iSecurityScheme; DWORD dwMessageSize; DWORD dwProviderReserved; WCHAR szProtocol[256]; };
struct WSANETWORKEVENTS { int32_t lNetworkEvents; int32_t iErrorCode[10]; };
struct WSAMSG { struct SOCKADDR *name; INT namelen; struct WSABUF *lpBuffers; ULONG dwBufferCount; WSABUF Control; ULONG dwFlags; };
typedef pollfd WSAPOLLFD;
struct pollfd { SOCKET fd; SHORT events; SHORT revents; };
struct IP_MREQ { IN_ADDR imr_multiaddr; IN_ADDR imr_interface; };
struct SOCKET_ADDRESS { struct SOCKADDR *lpSockaddr; INT iSockaddrLength; };
struct TRANSMIT_FILE_BUFFERS { LPVOID Head; DWORD HeadLength; LPVOID Tail; DWORD TailLength; };
struct IP_ADAPTER_INFO { struct IP_ADAPTER_INFO *Next; DWORD ComboIndex; char AdapterName[260]; char Description[132]; UINT AddressLength; BYTE Address[8]; DWORD Index; UINT Type; UINT DhcpEnabled; struct IP_ADDR_STRING *CurrentIpAddress; IP_ADDR_STRING IpAddressList; IP_ADDR_STRING GatewayList; IP_ADDR_STRING DhcpServer; BOOL HaveWins; IP_ADDR_STRING PrimaryWinsServer; IP_ADDR_STRING SecondaryWinsServer; time_t LeaseObtained; time_t LeaseExpires; };
struct IP_ADDR_STRING { struct IP_ADDR_STRING *Next; IP_ADDRESS_STRING IpAddress; IP_ADDRESS_STRING IpMask; DWORD Context; };
struct IP_ADAPTER_ADDRESSES_LH { union { ULONGLONG Alignment; struct { ULONG Length; IF_INDEX IfIndex; }; }; struct IP_ADAPTER_ADDRESSES_LH *Next; PCHAR AdapterName; struct IP_ADAPTER_UNICAST_ADDRESS_LH *FirstUnicastAddress; struct IP_ADAPTER_ANYCAST_ADDRESS_XP *FirstAnycastAddress; struct IP_ADAPTER_MULTICAST_ADDRESS_XP *FirstMulticastAddress; struct IP_ADAPTER_DNS_SERVER_ADDRESS_XP *FirstDnsServerAddress; PWCHAR DnsSuffix; PWCHAR Description; PWCHAR FriendlyName; BYTE PhysicalAddress[8]; ULONG PhysicalAddressLength; union { ULONG Flags; struct { ULONG DdnsEnabled : 1; ULONG RegisterAdapterSuffix : 1; ULONG Dhcpv4Enabled : 1; ULONG ReceiveOnly : 1; ULONG NoMulticast : 1; ULONG Ipv6OtherStatefulConfig : 1; ULONG NetbiosOverTcpipEnabled : 1; ULONG Ipv4Enabled : 1; ULONG Ipv6Enabled : 1; ULONG Ipv6ManagedAddressConfigurationSupported : 1; }; }; ULONG Mtu; IFTYPE IfType; IF_OPER_STATUS OperStatus; IF_INDEX Ipv6IfIndex; ULONG ZoneIndices[16]; struct IP_ADAPTER_PREFIX_XP *FirstPrefix; ULONG64 TransmitLinkSpeed; ULONG64 ReceiveLinkSpeed; struct IP_ADAPTER_WINS_SERVER_ADDRESS_LH *FirstWinsServerAddress; struct IP_ADAPTER_GATEWAY_ADDRESS_LH *FirstGatewayAddress; ULONG Ipv4Metric; ULONG Ipv6Metric; NET_LUID_LH Luid; SOCKET_ADDRESS Dhcpv4Server; NET_IF_COMPARTMENT_ID CompartmentId; GUID NetworkGuid; NET_IF_CONNECTION_TYPE ConnectionType; TUNNEL_TYPE TunnelType; SOCKET_ADDRESS Dhcpv6Server; BYTE Dhcpv6ClientDuid[130]; ULONG Dhcpv6ClientDuidLength; ULONG Dhcpv6Iaid; struct IP_ADAPTER_DNS_SUFFIX *FirstDnsSuffix; };
struct IP_ADAPTER_UNICAST_ADDRESS_LH { union { ULONGLONG Alignment; struct { ULONG Length; DWORD Flags; }; }; struct IP_ADAPTER_UNICAST_ADDRESS_LH *Next; SOCKET_ADDRESS Address; NL_PREFIX_ORIGIN PrefixOrigin; NL_SUFFIX_ORIGIN SuffixOrigin; NL_DAD_STATE DadState; ULONG ValidLifetime; ULONG PreferredLifetime; ULONG LeaseLifetime; UINT8 OnLinkPrefixLength; };
typedef MIB_TCPROW_LH MIB_TCPROW;
struct MIB_TCPROW_LH { union { DWORD dwState; MIB_TCP_STATE State; }; DWORD dwLocalAddr; DWORD dwLocalPort; DWORD dwRemoteAddr; DWORD dwRemotePort; };
struct MIB_TCPROW_OWNER_PID { DWORD dwState; IPV4_ADDRESS dwLocalAddr; DWORD dwLocalPort; IPV4_ADDRESS dwRemoteAddr; DWORD dwRemotePort; DWORD dwOwningPid; };
struct MIB_TCPTABLE_OWNER_PID { DWORD dwNumEntries; MIB_TCPROW_OWNER_PID table[1]; };
struct MIB_TCPROW_OWNER_MODULE { DWORD dwState; DWORD dwLocalAddr; DWORD dwLocalPort; DWORD dwRemoteAddr; DWORD dwRemotePort; DWORD dwOwningPid; LARGE_INTEGER liCreateTimestamp; ULONGLONG OwningModuleInfo[16]; };
struct MIB_TCP6ROW_OWNER_PID { UCHAR ucLocalAddr[16]; DWORD dwLocalScopeId; DWORD dwLocalPort; UCHAR ucRemoteAddr[16]; DWORD dwRemoteScopeId; DWORD dwRemotePort; DWORD dwState; DWORD dwOwningPid; };
struct MIB_UDPROW_OWNER_PID { DWORD dwLocalAddr; DWORD dwLocalPort; DWORD dwOwningPid; };
struct MIB_IPFORWARDROW { DWORD dwForwardDest; DWORD dwForwardMask; DWORD dwForwardPolicy; DWORD dwForwardNextHop; IF_INDEX dwForwardIfIndex; union { DWORD dwForwardType; MIB_IPFORWARD_TYPE ForwardType; }; union { DWORD dwForwardProto; NL_ROUTE_PROTOCOL ForwardProto; }; DWORD dwForwardAge; DWORD dwForwardNextHopAS; DWORD dwForwardMetric1; DWORD dwForwardMetric2; DWORD dwForwardMetric3; DWORD dwForwardMetric4; DWORD dwForwardMetric5; };
typedef MIB_IPADDRROW_XP MIB_IPADDRROW;
struct MIB_IPADDRROW_XP { DWORD dwAddr; IF_INDEX dwIndex; DWORD dwMask; DWORD dwBCastAddr; DWORD dwReasmSize; uint16_t unused1; uint16_t wType; };
struct MIB_IFROW { WCHAR wszName[256]; IF_INDEX dwIndex; IFTYPE dwType; DWORD dwMtu; DWORD dwSpeed; DWORD dwPhysAddrLen; UCHAR bPhysAddr[8]; DWORD dwAdminStatus; INTERNAL_IF_OPER_STATUS dwOperStatus; DWORD dwLastChange; DWORD dwInOctets; DWORD dwInUcastPkts; DWORD dwInNUcastPkts; DWORD dwInDiscards; DWORD dwInErrors; DWORD dwInUnknownProtos; DWORD dwOutOctets; DWORD dwOutUcastPkts; DWORD dwOutNUcastPkts; DWORD dwOutDiscards; DWORD dwOutErrors; DWORD dwOutQLen; DWORD dwDescrLen; UCHAR bDescr[256]; };
typedef FIXED_INFO_W2KSP1 FIXED_INFO;
struct FIXED_INFO_W2KSP1 { char HostName[132]; char DomainName[132]; struct IP_ADDR_STRING *CurrentDnsServer; IP_ADDR_STRING DnsServerList; UINT NodeType; char ScopeId[260]; UINT EnableRouting; UINT EnableProxy; UINT EnableDns; };
typedef BLOBHEADER PUBLICKEYSTRUC;
struct BLOBHEADER { KEY_BLOB_TYPE bType; BYTE bVersion; WORD reserved; ALG_ID_ENUM aiKeyAlg; };
struct RSAPUBKEY { char magic[4]; DWORD bitlen; DWORD pubexp; };
typedef DHPUBKEY DSSPUBKEY;
struct DHPUBKEY { char magic[4]; DWORD bitlen; };
struct DSSSEED { DWORD counter; BYTE seed[20]; };
typedef CRYPT_INTEGER_BLOB CRYPT_DATA_BLOB;
struct CRYPT_INTEGER_BLOB { DWORD cbData; BYTE *pbData; };
struct CRYPT_ALGORITHM_IDENTIFIER { LPSTR pszObjId; CRYPT_INTEGER_BLOB Parameters; };
struct CRYPT_BIT_BLOB { DWORD cbData; BYTE *pbData; DWORD cUnusedBits; };
struct CERT_CONTEXT { DWORD dwCertEncodingType; BYTE *pbCertEncoded; DWORD cbCertEncoded; struct CERT_INFO *pCertInfo; void *hCertStore; };
struct CERT_INFO { DWORD dwVersion; CRYPT_INTEGER_BLOB SerialNumber; CRYPT_ALGORITHM_IDENTIFIER SignatureAlgorithm; CRYPT_INTEGER_BLOB Issuer; FILETIME NotBefore; FILETIME NotAfter; CRYPT_INTEGER_BLOB Subject; CERT_PUBLIC_KEY_INFO SubjectPublicKeyInfo; CRYPT_BIT_BLOB IssuerUniqueId; CRYPT_BIT_BLOB SubjectUniqueId; DWORD cExtension; struct CERT_EXTENSION *rgExtension; };
struct CERT_PUBLIC_KEY_INFO { CRYPT_ALGORITHM_IDENTIFIER Algorithm; CRYPT_BIT_BLOB PublicKey; };
struct CERT_EXTENSION { LPSTR pszObjId; BOOL fCritical; CRYPT_INTEGER_BLOB Value; };
struct CERT_NAME_INFO { DWORD cRDN; struct CERT_RDN *rgRDN; };
struct CERT_CHAIN_PARA { DWORD cbSize; CERT_USAGE_MATCH RequestedUsage; };
struct CRL_CONTEXT { DWORD dwCertEncodingType; BYTE *pbCrlEncoded; DWORD cbCrlEncoded; struct CRL_INFO *pCrlInfo; void *hCertStore; };
struct CMSG_SIGNER_INFO { DWORD dwVersion; CRYPT_INTEGER_BLOB Issuer; CRYPT_INTEGER_BLOB SerialNumber; CRYPT_ALGORITHM_IDENTIFIER HashAlgorithm; CRYPT_ALGORITHM_IDENTIFIER HashEncryptionAlgorithm; CRYPT_INTEGER_BLOB EncryptedHash; CRYPT_ATTRIBUTES AuthAttrs; CRYPT_ATTRIBUTES UnauthAttrs; };
struct CRYPT_ATTRIBUTE { LPSTR pszObjId; DWORD cValue; struct CRYPT_INTEGER_BLOB *rgValue; };
struct CRYPT_KEY_PROV_INFO { LPWSTR pwszContainerName; LPWSTR pwszProvName; DWORD dwProvType; DWORD dwFlags; DWORD cProvParam; struct CRYPT_KEY_PROV_PARAM *rgProvParam; DWORD dwKeySpec; };
struct CRYPTPROTECT_PROMPTSTRUCT { DWORD cbSize; DWORD dwPromptFlags; HWND hwndApp; LPCWSTR szPrompt; };
struct PROV_ENUMALGS { ALG_ID aiAlgid; DWORD dwBitLen; DWORD dwNameLen; CHAR szName[20]; };
struct PROV_ENUMALGS_EX { ALG_ID aiAlgid; DWORD dwDefaultLen; DWORD dwMinLen; DWORD dwMaxLen; DWORD dwProtocols; DWORD dwNameLen; CHAR szName[20]; DWORD dwLongNameLen; CHAR szLongName[40]; };
struct HMAC_INFO { ALG_ID HashAlgid; BYTE *pbInnerString; DWORD cbInnerString; BYTE *pbOuterString; DWORD cbOuterString; };
struct BCRYPT_KEY_BLOB { BCRYPT_MAGIC Magic; };
struct BCRYPT_RSAKEY_BLOB { BCRYPT_MAGIC Magic; ULONG BitLength; ULONG cbPublicExp; ULONG cbModulus; ULONG cbPrime1; ULONG cbPrime2; };
struct BCRYPT_ECCKEY_BLOB { BCRYPT_MAGIC dwMagic; ULONG cbKey; };
struct BCRYPT_DH_KEY_BLOB { BCRYPT_MAGIC dwMagic; ULONG cbKey; };
struct BCRYPT_DSA_KEY_BLOB { BCRYPT_MAGIC dwMagic; ULONG cbKey; UCHAR Count[4]; UCHAR Seed[20]; UCHAR q[20]; };
struct BCRYPT_DSA_KEY_BLOB_V2 { BCRYPT_MAGIC dwMagic; ULONG cbKey; HASHALGORITHM_ENUM hashAlgorithm; DSAFIPSVERSION_ENUM standardVersion; ULONG cbSeedLength; ULONG cbGroupSize; UCHAR Count[4]; };
struct BCRYPT_KEY_DATA_BLOB_HEADER { BCRYPT_MAGIC dwMagic; ULONG dwVersion; ULONG cbKeyData; };
struct BCRYPT_OAEP_PADDING_INFO { LPCWSTR pszAlgId; UCHAR *pbLabel; ULONG cbLabel; };
struct BCRYPT_PKCS1_PADDING_INFO { LPCWSTR pszAlgId; };
struct BCRYPT_PSS_PADDING_INFO { LPCWSTR pszAlgId; ULONG cbSalt; };
struct BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO { ULONG cbSize; ULONG dwInfoVersion; UCHAR *pbNonce; ULONG cbNonce; UCHAR *pbAuthData; ULONG cbAuthData; UCHAR *pbTag; ULONG cbTag; UCHAR *pbMacContext; ULONG cbMacContext; ULONG cbAAD; ULONGLONG cbData; ULONG dwFlags; };
struct BCRYPT_KEY_LENGTHS_STRUCT { ULONG dwMinLength; ULONG dwMaxLength; ULONG dwIncrement; };
struct BCRYPT_ALGORITHM_IDENTIFIER { LPWSTR pszName; ULONG dwClass; ULONG dwFlags; };
struct BCryptBuffer { ULONG cbBuffer; ULONG BufferType; PVOID pvBuffer; };
struct BCryptBufferDesc { ULONG ulVersion; ULONG cBuffers; struct BCryptBuffer *pBuffers; };
struct WINTRUST_DATA { DWORD cbStruct; LPVOID pPolicyCallbackData; LPVOID pSIPClientData; DWORD dwUIChoice; DWORD fdwRevocationChecks; DWORD dwUnionChoice; union { struct WINTRUST_FILE_INFO_ *pFile; struct WINTRUST_CATALOG_INFO_ *pCatalog; struct WINTRUST_BLOB_INFO_ *pBlob; struct WINTRUST_SGNR_INFO_ *pSgnr; struct WINTRUST_CERT_INFO_ *pCert; struct WINTRUST_DETACHED_SIG_INFO_ *pDetachedSig; }; DWORD dwStateAction; HANDLE hWVTStateData; WCHAR *pwszURLReference; DWORD dwProvFlags; DWORD dwUIContext; struct WINTRUST_SIGNATURE_SETTINGS_ *pSignatureSettings; };
typedef WINTRUST_FILE_INFO_ WINTRUST_FILE_INFO;
struct WINTRUST_FILE_INFO_ { DWORD cbStruct; LPCWSTR pcwszFilePath; HANDLE hFile; GUID *pgKnownSubject; };
typedef WINTRUST_CATALOG_INFO_ WINTRUST_CATALOG_INFO;
struct WINTRUST_CATALOG_INFO_ { DWORD cbStruct; DWORD dwCatalogVersion; LPCWSTR pcwszCatalogFilePath; LPCWSTR pcwszMemberTag; LPCWSTR pcwszMemberFilePath; HANDLE hMemberFile; BYTE *pbCalculatedFileHash; DWORD cbCalculatedFileHash; struct CTL_CONTEXT *pcCatalogContext; void *hCatAdmin; };
struct SPC_INDIRECT_DATA_CONTENT { CRYPT_ATTRIBUTE_TYPE_VALUE Data; CRYPT_ALGORITHM_IDENTIFIER DigestAlgorithm; CRYPT_INTEGER_BLOB Digest; };
struct SecBuffer { uint32_t cbBuffer; uint32_t BufferType; void *pvBuffer; };
struct SecBufferDesc { uint32_t ulVersion; uint32_t cBuffers; struct SecBuffer *pBuffers; };
struct SecHandle { ULONG_PTR dwLower; ULONG_PTR dwUpper; };
struct SEC_WINNT_AUTH_IDENTITY_W { uint16_t *User; uint32_t UserLength; uint16_t *Domain; uint32_t DomainLength; uint16_t *Password; uint32_t PasswordLength; uint32_t Flags; };
struct SecPkgInfoW { uint32_t fCapabilities; uint16_t wVersion; uint16_t wRPCID; uint32_t cbMaxToken; WCHAR *Name; WCHAR *Comment; };
#pragma pack(push, 4)
struct MINIDUMP_HEADER { char Signature[4]; hex32 Version; ULONG32 NumberOfStreams; FILEOFFSET(MINIDUMP_DIRECTORY[NumberOfStreams]) StreamDirectoryRva; ULONG32 CheckSum; union { ULONG32 Reserved; time32_t TimeDateStamp; }; MINIDUMP_TYPE64 Flags; };
#pragma pack(pop)
struct MINIDUMP_LOCATION_DESCRIPTOR { ULONG32 DataSize; FILEOFFSET(BYTE[DataSize]) Rva; };
#pragma pack(push, 4)
struct MINIDUMP_LOCATION_DESCRIPTOR64 { ULONG64 DataSize; hex64 Rva; };
#pragma pack(pop)
#pragma pack(push, 4)
struct MINIDUMP_MEMORY_DESCRIPTOR { hex64 StartOfMemoryRange; MINIDUMP_LOCATION_DESCRIPTOR Memory; };
#pragma pack(pop)
#pragma pack(push, 4)
struct MINIDUMP_MEMORY_DESCRIPTOR64 { hex64 StartOfMemoryRange; ULONG64 DataSize; };
#pragma pack(pop)
struct MINIDUMP_DIRECTORY { MINIDUMP_STREAM_TYPE StreamType; MINIDUMP_LOCATION_DESCRIPTOR Location; };
struct MINIDUMP_STRING { ULONG32 Length; WCHAR Buffer[]; };
struct MINIDUMP_SYSTEM_INFO { PROCESSOR_ARCHITECTURE ProcessorArchitecture; USHORT ProcessorLevel; USHORT ProcessorRevision; union { USHORT Reserved0; struct { UCHAR NumberOfProcessors; VER_PRODUCT_TYPE ProductType; }; }; ULONG32 MajorVersion; ULONG32 MinorVersion; ULONG32 BuildNumber; VER_PLATFORM PlatformId; FILEOFFSET(MINIDUMP_STRING) CSDVersionRva; union { ULONG32 Reserved1; struct { VER_SUITE SuiteMask; USHORT Reserved2; }; }; CPU_INFORMATION Cpu; };
#pragma pack(push, 4)
struct MINIDUMP_THREAD { ULONG32 ThreadId; ULONG32 SuspendCount; ULONG32 PriorityClass; ULONG32 Priority; hex64 Teb; MINIDUMP_MEMORY_DESCRIPTOR Stack; MINIDUMP_LOCATION_DESCRIPTOR ThreadContext; };
#pragma pack(pop)
struct MINIDUMP_THREAD_LIST { ULONG32 NumberOfThreads; MINIDUMP_THREAD Threads[]; };
#pragma pack(push, 4)
struct MINIDUMP_THREAD_EX { ULONG32 ThreadId; ULONG32 SuspendCount; ULONG32 PriorityClass; ULONG32 Priority; ULONG64 Teb; MINIDUMP_MEMORY_DESCRIPTOR Stack; MINIDUMP_LOCATION_DESCRIPTOR ThreadContext; MINIDUMP_MEMORY_DESCRIPTOR BackingStore; };
#pragma pack(pop)
struct MINIDUMP_THREAD_EX_LIST { ULONG32 NumberOfThreads; MINIDUMP_THREAD_EX Threads[]; };
#pragma pack(push, 4)
struct MINIDUMP_EXCEPTION { NTSTATUS ExceptionCode; EXCEPTION_FLAGS ExceptionFlags; ULONG64 ExceptionRecord; hex64 ExceptionAddress; ULONG32 NumberParameters; ULONG32 __unusedAlignment; ULONG64 ExceptionInformation[15]; };
#pragma pack(pop)
struct MINIDUMP_EXCEPTION_STREAM { ULONG32 ThreadId; ULONG32 __alignment; MINIDUMP_EXCEPTION ExceptionRecord; MINIDUMP_LOCATION_DESCRIPTOR ThreadContext; };
#pragma pack(push, 4)
struct MINIDUMP_MODULE { hex64 BaseOfImage; ULONG32 SizeOfImage; hex32 CheckSum; time32_t TimeDateStamp; FILEOFFSET(MINIDUMP_STRING) ModuleNameRva; VS_FIXEDFILEINFO VersionInfo; MINIDUMP_LOCATION_DESCRIPTOR CvRecord; MINIDUMP_LOCATION_DESCRIPTOR MiscRecord; ULONG64 Reserved0; ULONG64 Reserved1; };
#pragma pack(pop)
struct MINIDUMP_MODULE_LIST { ULONG32 NumberOfModules; MINIDUMP_MODULE Modules[]; };
struct MINIDUMP_MEMORY_LIST { ULONG32 NumberOfMemoryRanges; MINIDUMP_MEMORY_DESCRIPTOR MemoryRanges[]; };
#pragma pack(push, 4)
struct MINIDUMP_MEMORY64_LIST { ULONG64 NumberOfMemoryRanges; hex64 BaseRva; MINIDUMP_MEMORY_DESCRIPTOR64 MemoryRanges[]; };
#pragma pack(pop)
#ifdef _WIN64
#pragma pack(push, 4)
struct MINIDUMP_EXCEPTION_INFORMATION { DWORD ThreadId; struct EXCEPTION_POINTERS *ExceptionPointers; BOOL ClientPointers; };
#pragma pack(pop)
#else
struct MINIDUMP_EXCEPTION_INFORMATION { DWORD ThreadId; struct EXCEPTION_POINTERS *ExceptionPointers; BOOL ClientPointers; };
#endif
struct MINIDUMP_HANDLE_OBJECT_INFORMATION { FILEOFFSET(MINIDUMP_HANDLE_OBJECT_INFORMATION) NextInfoRva; ULONG32 InfoType; ULONG32 SizeOfInfo; };
#pragma pack(push, 4)
struct MINIDUMP_HANDLE_DESCRIPTOR { ULONG64 Handle; FILEOFFSET(MINIDUMP_STRING) TypeNameRva; FILEOFFSET(MINIDUMP_STRING) ObjectNameRva; ULONG32 Attributes; hex32 GrantedAccess; ULONG32 HandleCount; ULONG32 PointerCount; };
#pragma pack(pop)
#pragma pack(push, 4)
struct MINIDUMP_HANDLE_DESCRIPTOR_2 { ULONG64 Handle; FILEOFFSET(MINIDUMP_STRING) TypeNameRva; FILEOFFSET(MINIDUMP_STRING) ObjectNameRva; ULONG32 Attributes; hex32 GrantedAccess; ULONG32 HandleCount; ULONG32 PointerCount; FILEOFFSET(MINIDUMP_HANDLE_OBJECT_INFORMATION) ObjectInfoRva; ULONG32 Reserved0; };
#pragma pack(pop)
struct MINIDUMP_HANDLE_DATA_STREAM { ULONG32 SizeOfHeader; ULONG32 SizeOfDescriptor; ULONG32 NumberOfDescriptors; ULONG32 Reserved; };
struct MINIDUMP_HANDLE_OPERATION_LIST { ULONG32 SizeOfHeader; ULONG32 SizeOfEntry; ULONG32 NumberOfEntries; ULONG32 Reserved; };
#pragma pack(push, 4)
struct MINIDUMP_UNLOADED_MODULE { hex64 BaseOfImage; ULONG32 SizeOfImage; hex32 CheckSum; time32_t TimeDateStamp; FILEOFFSET(MINIDUMP_STRING) ModuleNameRva; };
#pragma pack(pop)
struct MINIDUMP_UNLOADED_MODULE_LIST { ULONG32 SizeOfHeader; ULONG32 SizeOfEntry; ULONG32 NumberOfEntries; };
struct MINIDUMP_MISC_INFO { ULONG32 SizeOfInfo; ULONG32 Flags1; ULONG32 ProcessId; time32_t ProcessCreateTime; ULONG32 ProcessUserTime; ULONG32 ProcessKernelTime; };
struct MINIDUMP_MISC_INFO_5 { ULONG32 SizeOfInfo; ULONG32 Flags1; ULONG32 ProcessId; time32_t ProcessCreateTime; ULONG32 ProcessUserTime; ULONG32 ProcessKernelTime; ULONG32 ProcessorMaxMhz; ULONG32 ProcessorCurrentMhz; ULONG32 ProcessorMhzLimit; ULONG32 ProcessorMaxIdleState; ULONG32 ProcessorCurrentIdleState; ULONG32 ProcessIntegrityLevel; ULONG32 ProcessExecuteFlags; ULONG32 ProtectedProcess; ULONG32 TimeZoneId; TIME_ZONE_INFORMATION TimeZone; WCHAR BuildString[260]; WCHAR DbgBldStr[40]; XSTATE_CONFIG_FEATURE_MSC_INFO XStateData; ULONG32 ProcessCookie; };
#pragma pack(push, 4)
struct MINIDUMP_MEMORY_INFO { hex64 BaseAddress; hex64 AllocationBase; PAGE_PROTECTION AllocationProtect; ULONG32 __alignment1; hex64 RegionSize; MEM_STATE State; PAGE_PROTECTION Protect; MEM_TYPE Type; ULONG32 __alignment2; };
#pragma pack(pop)
#pragma pack(push, 4)
struct MINIDUMP_MEMORY_INFO_LIST { ULONG SizeOfHeader; ULONG SizeOfEntry; ULONG64 NumberOfEntries; };
#pragma pack(pop)
#pragma pack(push, 4)
struct MINIDUMP_THREAD_INFO { ULONG32 ThreadId; ULONG32 DumpFlags; ULONG32 DumpError; NTSTATUS ExitStatus; filetime_t CreateTime; filetime_t ExitTime; ULONG64 KernelTime; ULONG64 UserTime; hex64 StartAddress; hex64 Affinity; };
#pragma pack(pop)
struct MINIDUMP_THREAD_INFO_LIST { ULONG SizeOfHeader; ULONG SizeOfEntry; ULONG NumberOfEntries; };
#pragma pack(push, 4)
struct MINIDUMP_THREAD_NAME { ULONG ThreadId; hex64 RvaOfThreadName; };
#pragma pack(pop)
struct MINIDUMP_THREAD_NAME_LIST { ULONG NumberOfThreadNames; MINIDUMP_THREAD_NAME ThreadNames[]; };
#pragma pack(push, 4)
struct MINIDUMP_TOKEN_INFO_HEADER { ULONG TokenSize; ULONG TokenId; ULONG64 TokenHandle; };
#pragma pack(pop)
struct MINIDUMP_SYSTEM_MEMORY_INFO_1 { USHORT Revision; USHORT Flags; MINIDUMP_SYSTEM_BASIC_INFORMATION BasicInfo; MINIDUMP_SYSTEM_FILECACHE_INFORMATION FileCacheInfo; MINIDUMP_SYSTEM_BASIC_PERFORMANCE_INFORMATION BasicPerfInfo; MINIDUMP_SYSTEM_PERFORMANCE_INFORMATION PerfInfo; };
#pragma pack(push, 4)
struct MINIDUMP_PROCESS_VM_COUNTERS_1 { USHORT Revision; ULONG PageFaultCount; ULONG64 PeakWorkingSetSize; ULONG64 WorkingSetSize; ULONG64 QuotaPeakPagedPoolUsage; ULONG64 QuotaPagedPoolUsage; ULONG64 QuotaPeakNonPagedPoolUsage; ULONG64 QuotaNonPagedPoolUsage; ULONG64 PagefileUsage; ULONG64 PeakPagefileUsage; ULONG64 PrivateUsage; };
#pragma pack(pop)
struct MINIDUMP_USER_RECORD { ULONG32 Type; MINIDUMP_LOCATION_DESCRIPTOR Memory; };
#ifdef _WIN64
#pragma pack(push, 4)
struct MINIDUMP_USER_STREAM { ULONG32 Type; ULONG BufferSize; PVOID Buffer; };
#pragma pack(pop)
#else
struct MINIDUMP_USER_STREAM { ULONG32 Type; ULONG BufferSize; PVOID Buffer; };
#endif
#ifdef _WIN64
#pragma pack(push, 4)
struct MINIDUMP_USER_STREAM_INFORMATION { ULONG UserStreamCount; struct MINIDUMP_USER_STREAM *UserStreamArray; };
#pragma pack(pop)
#else
struct MINIDUMP_USER_STREAM_INFORMATION { ULONG UserStreamCount; struct MINIDUMP_USER_STREAM *UserStreamArray; };
#endif
#ifdef _WIN64
#pragma pack(push, 4)
struct MINIDUMP_CALLBACK_INPUT { ULONG ProcessId; HANDLE ProcessHandle; ULONG CallbackType; union { HRESULT Status; MINIDUMP_THREAD_CALLBACK Thread; MINIDUMP_THREAD_EX_CALLBACK ThreadEx; MINIDUMP_MODULE_CALLBACK Module; MINIDUMP_INCLUDE_THREAD_CALLBACK IncludeThread; MINIDUMP_INCLUDE_MODULE_CALLBACK IncludeModule; MINIDUMP_IO_CALLBACK Io; MINIDUMP_READ_MEMORY_FAILURE_CALLBACK ReadMemoryFailure; ULONG SecondaryFlags; MINIDUMP_VM_QUERY_CALLBACK VmQuery; MINIDUMP_VM_PRE_READ_CALLBACK VmPreRead; MINIDUMP_VM_POST_READ_CALLBACK VmPostRead; MINIDUMP_COMPRESSED_MEMORY_STREAM_FINISH_CALLBACK CompressedMemoryStreamFinish; }; };
#pragma pack(pop)
#else
struct MINIDUMP_CALLBACK_INPUT { ULONG ProcessId; HANDLE ProcessHandle; ULONG CallbackType; union { HRESULT Status; MINIDUMP_THREAD_CALLBACK Thread; MINIDUMP_THREAD_EX_CALLBACK ThreadEx; MINIDUMP_MODULE_CALLBACK Module; MINIDUMP_INCLUDE_THREAD_CALLBACK IncludeThread; MINIDUMP_INCLUDE_MODULE_CALLBACK IncludeModule; MINIDUMP_IO_CALLBACK Io; MINIDUMP_READ_MEMORY_FAILURE_CALLBACK ReadMemoryFailure; ULONG SecondaryFlags; MINIDUMP_VM_QUERY_CALLBACK VmQuery; MINIDUMP_VM_PRE_READ_CALLBACK VmPreRead; MINIDUMP_VM_POST_READ_CALLBACK VmPostRead; MINIDUMP_COMPRESSED_MEMORY_STREAM_FINISH_CALLBACK CompressedMemoryStreamFinish; }; };
#endif
#pragma pack(push, 4)
struct MINIDUMP_CALLBACK_OUTPUT { union { ULONG ModuleWriteFlags; ULONG ThreadWriteFlags; ULONG SecondaryFlags; struct { ULONG64 MemoryBase; ULONG MemorySize; }; struct { BOOL CheckCancel; BOOL Cancel; }; HANDLE Handle; struct { MINIDUMP_MEMORY_INFO VmRegion; BOOL Continue; }; struct { HRESULT VmQueryStatus; MINIDUMP_MEMORY_INFO VmQueryResult; }; struct { HRESULT VmReadStatus; ULONG VmReadBytesCompleted; }; MINIDUMP_COMPRESSED_MEMORY_STREAM_START_CALLBACK CompressedMemoryStreamStart; HRESULT Status; }; };
#pragma pack(pop)
enum MINIDUMP_TYPE { MiniDumpNormal, MiniDumpWithDataSegs, MiniDumpWithFullMemory, MiniDumpWithHandleData = 4, MiniDumpFilterMemory = 8, MiniDumpScanMemory = 0x10, MiniDumpWithUnloadedModules = 0x20, MiniDumpWithIndirectlyReferencedMemory = 0x40, MiniDumpFilterModulePaths = 0x80, MiniDumpWithProcessThreadData = 0x100, MiniDumpWithPrivateReadWriteMemory = 0x200, MiniDumpWithoutOptionalData = 0x400, MiniDumpWithFullMemoryInfo = 0x800, MiniDumpWithThreadInfo = 0x1000, MiniDumpWithCodeSegs = 0x2000, MiniDumpWithoutAuxiliaryState = 0x4000, MiniDumpWithFullAuxiliaryState = 0x8000, MiniDumpWithPrivateWriteCopyMemory = 0x10000, MiniDumpIgnoreInaccessibleMemory = 0x20000, MiniDumpWithTokenInformation = 0x40000, MiniDumpWithModuleHeaders = 0x80000, MiniDumpFilterTriage = 0x100000, MiniDumpWithAvxXStateContext = 0x200000, MiniDumpWithIptTrace = 0x400000, MiniDumpScanInaccessiblePartialPages = 0x800000, MiniDumpFilterWriteCombinedMemory = 0x1000000, MiniDumpWithMemoryCompressed = 0x4000000, MiniDumpValidTypeFlags = 0x5ffffff, MiniDumpNoIgnoreInaccessibleMemory = 0x2000000, MiniDumpValidTypeFlagsEx = 0x7ffffff };
struct SYMBOL_INFO { ULONG SizeOfStruct; ULONG TypeIndex; ULONG64 Reserved[2]; ULONG Index; ULONG Size; ULONG64 ModBase; ULONG Flags; ULONG64 Value; ULONG64 Address; ULONG Register; ULONG Scope; ULONG Tag; ULONG NameLen; ULONG MaxNameLen; CHAR Name[1]; };
struct SYMBOL_INFOW { ULONG SizeOfStruct; ULONG TypeIndex; ULONG64 Reserved[2]; ULONG Index; ULONG Size; ULONG64 ModBase; ULONG Flags; ULONG64 Value; ULONG64 Address; ULONG Register; ULONG Scope; ULONG Tag; ULONG NameLen; ULONG MaxNameLen; WCHAR Name[1]; };
struct STACKFRAME64 { ADDRESS64 AddrPC; ADDRESS64 AddrReturn; ADDRESS64 AddrFrame; ADDRESS64 AddrStack; ADDRESS64 AddrBStore; PVOID FuncTableEntry; DWORD64 Params[4]; BOOL Far; BOOL Virtual; DWORD64 Reserved[3]; KDHELP64 KdHelp; };
struct STACKFRAME_EX { ADDRESS64 AddrPC; ADDRESS64 AddrReturn; ADDRESS64 AddrFrame; ADDRESS64 AddrStack; ADDRESS64 AddrBStore; PVOID FuncTableEntry; DWORD64 Params[4]; BOOL Far; BOOL Virtual; DWORD64 Reserved[3]; KDHELP64 KdHelp; DWORD StackFrameSize; DWORD InlineFrameContext; };
struct ADDRESS64 { DWORD64 Offset; WORD Segment; ADDRESS_MODE Mode; };
struct KDHELP64 { DWORD64 Thread; DWORD ThCallbackStack; DWORD ThCallbackBStore; DWORD NextCallback; DWORD FramePointer; DWORD64 KiCallUserMode; DWORD64 KeUserCallbackDispatcher; DWORD64 SystemRangeStart; DWORD64 KiUserExceptionDispatcher; DWORD64 StackBase; DWORD64 StackLimit; DWORD BuildVersion; DWORD RetpolineStubFunctionTableSize; DWORD64 RetpolineStubFunctionTable; DWORD RetpolineStubOffset; DWORD RetpolineStubSize; DWORD64 Reserved0[2]; };
struct IMAGEHLP_LINE64 { DWORD SizeOfStruct; PVOID Key; DWORD LineNumber; PCHAR FileName; DWORD64 Address; };
struct IMAGEHLP_MODULE64 { DWORD SizeOfStruct; DWORD64 BaseOfImage; DWORD ImageSize; time32_t TimeDateStamp; DWORD CheckSum; DWORD NumSyms; SYM_TYPE SymType; CHAR ModuleName[32]; CHAR ImageName[256]; CHAR LoadedImageName[256]; CHAR LoadedPdbName[256]; DWORD CVSig; CHAR CVData[780]; DWORD PdbSig; GUID PdbSig70; DWORD PdbAge; BOOL PdbUnmatched; BOOL DbgUnmatched; BOOL LineNumbers; BOOL GlobalSymbols; BOOL TypeInfo; BOOL SourceIndexed; BOOL Publics; DWORD MachineType; DWORD Reserved; };
struct IMAGEHLP_MODULEW64 { DWORD SizeOfStruct; DWORD64 BaseOfImage; DWORD ImageSize; time32_t TimeDateStamp; DWORD CheckSum; DWORD NumSyms; SYM_TYPE SymType; WCHAR ModuleName[32]; WCHAR ImageName[256]; WCHAR LoadedImageName[256]; WCHAR LoadedPdbName[256]; DWORD CVSig; WCHAR CVData[780]; DWORD PdbSig; GUID PdbSig70; DWORD PdbAge; BOOL PdbUnmatched; BOOL DbgUnmatched; BOOL LineNumbers; BOOL GlobalSymbols; BOOL TypeInfo; BOOL SourceIndexed; BOOL Publics; DWORD MachineType; DWORD Reserved; };
struct IMAGEHLP_SYMBOL64 { DWORD SizeOfStruct; DWORD64 Address; DWORD Size; DWORD Flags; DWORD MaxNameLength; CHAR Name[1]; };
struct TI_FINDCHILDREN_PARAMS { ULONG Count; ULONG Start; ULONG ChildId[1]; };
struct API_VERSION { USHORT MajorVersion; USHORT MinorVersion; USHORT Revision; USHORT Reserved; };
struct EVENT_TRACE_HEADER { USHORT Size; union { USHORT FieldTypeFlags; struct { UCHAR HeaderType; UCHAR MarkerFlags; }; }; union { ULONG Version; struct { UCHAR Type; UCHAR Level; USHORT Version; } Class; }; ULONG ThreadId; ULONG ProcessId; LARGE_INTEGER TimeStamp; union { GUID Guid; ULONGLONG GuidPtr; }; union { struct { ULONG KernelTime; ULONG UserTime; }; ULONG64 ProcessorTime; struct { ULONG ClientContext; ULONG Flags; }; }; };
struct EVENT_TRACE { EVENT_TRACE_HEADER Header; ULONG InstanceId; ULONG ParentInstanceId; GUID ParentGuid; PVOID MofData; ULONG MofLength; union { ULONG ClientContext; ETW_BUFFER_CONTEXT BufferContext; }; };
struct EVENT_TRACE_PROPERTIES { WNODE_HEADER Wnode; ULONG BufferSize; ULONG MinimumBuffers; ULONG MaximumBuffers; ULONG MaximumFileSize; ULONG LogFileMode; ULONG FlushTimer; ULONG EnableFlags; union { LONG AgeLimit; LONG FlushThreshold; }; ULONG NumberOfBuffers; ULONG FreeBuffers; ULONG EventsLost; ULONG BuffersWritten; ULONG LogBuffersLost; ULONG RealTimeBuffersLost; HANDLE LoggerThreadId; ULONG LogFileNameOffset; ULONG LoggerNameOffset; };
struct EVENT_TRACE_LOGFILEW { LPWSTR LogFileName; LPWSTR LoggerName; LONGLONG CurrentTime; ULONG BuffersRead; union { ULONG LogFileMode; ULONG ProcessTraceMode; }; EVENT_TRACE CurrentEvent; TRACE_LOGFILE_HEADER LogfileHeader; PEVENT_TRACE_BUFFER_CALLBACKW BufferCallback; ULONG BufferSize; ULONG Filled; ULONG EventsLost; union { PEVENT_CALLBACK EventCallback; PEVENT_RECORD_CALLBACK EventRecordCallback; }; ULONG IsKernelTrace; PVOID Context; };
struct TRACE_LOGFILE_HEADER { ULONG BufferSize; union { ULONG Version; struct { UCHAR MajorVersion; UCHAR MinorVersion; UCHAR SubVersion; UCHAR SubMinorVersion; } VersionDetail; }; ULONG ProviderVersion; ULONG NumberOfProcessors; LARGE_INTEGER EndTime; ULONG TimerResolution; ULONG MaximumFileSize; ULONG LogFileMode; ULONG BuffersWritten; union { GUID LogInstanceGuid; struct { ULONG StartBuffers; ULONG PointerSize; ULONG EventsLost; ULONG CpuSpeedInMHz; }; }; LPWSTR LoggerName; LPWSTR LogFileName; TIME_ZONE_INFORMATION TimeZone; LARGE_INTEGER BootTime; LARGE_INTEGER PerfFreq; LARGE_INTEGER StartTime; ULONG ReservedFlags; ULONG BuffersLost; };
struct WNODE_HEADER { ULONG BufferSize; ULONG ProviderId; union { ULONG64 HistoricalContext; struct { ULONG Version; ULONG Linkage; }; }; union { ULONG CountLost; HANDLE KernelHandle; LARGE_INTEGER TimeStamp; }; GUID Guid; ULONG ClientContext; ULONG Flags; };
struct EVENT_HEADER { USHORT Size; USHORT HeaderType; USHORT Flags; USHORT EventProperty; ULONG ThreadId; ULONG ProcessId; LARGE_INTEGER TimeStamp; GUID ProviderId; EVENT_DESCRIPTOR EventDescriptor; union { struct { ULONG KernelTime; ULONG UserTime; }; ULONG64 ProcessorTime; }; GUID ActivityId; };
struct EVENT_RECORD { EVENT_HEADER EventHeader; ETW_BUFFER_CONTEXT BufferContext; USHORT ExtendedDataCount; USHORT UserDataLength; struct EVENT_HEADER_EXTENDED_DATA_ITEM *ExtendedData; PVOID UserData; PVOID UserContext; };
struct EVENT_DESCRIPTOR { USHORT Id; UCHAR Version; UCHAR Channel; UCHAR Level; UCHAR Opcode; USHORT Task; ULONGLONG Keyword; };
struct EVENT_DATA_DESCRIPTOR { ULONGLONG Ptr; ULONG Size; union { ULONG Reserved; struct { UCHAR Type; UCHAR Reserved1; USHORT Reserved2; }; }; };
struct EVENT_FILTER_DESCRIPTOR { ULONGLONG Ptr; ULONG Size; ULONG Type; };
struct EVENT_HEADER_EXTENDED_DATA_ITEM { USHORT Reserved1; USHORT ExtType; struct { USHORT Linkage : 1; USHORT Reserved2 : 15; }; USHORT DataSize; ULONGLONG DataPtr; };
struct ETW_BUFFER_CONTEXT { union { struct { UCHAR ProcessorNumber; UCHAR Alignment; }; USHORT ProcessorIndex; }; USHORT LoggerId; };
struct ENABLE_TRACE_PARAMETERS { ULONG Version; ULONG EnableProperty; ULONG ControlFlags; GUID SourceId; struct EVENT_FILTER_DESCRIPTOR *EnableFilterDesc; ULONG FilterDescCount; };
struct VARIANT { union { struct { VARTYPE vt; WORD wReserved1; WORD wReserved2; WORD wReserved3; union { LONGLONG llVal; LONG lVal; BYTE bVal; SHORT iVal; FLOAT fltVal; DOUBLE dblVal; VARIANT_BOOL boolVal; VARIANT_BOOL __OBSOLETE__VARIANT_BOOL; SCODE scode; CY cyVal; DATE date; BSTR bstrVal; struct IUnknown *punkVal; struct IDispatch *pdispVal; struct SAFEARRAY *parray; BYTE *pbVal; SHORT *piVal; LONG *plVal; LONGLONG *pllVal; FLOAT *pfltVal; DOUBLE *pdblVal; VARIANT_BOOL *pboolVal; VARIANT_BOOL *__OBSOLETE__VARIANT_PBOOL; SCODE *pscode; struct CY *pcyVal; DATE *pdate; BSTR *pbstrVal; struct IUnknown **ppunkVal; struct IDispatch **ppdispVal; struct SAFEARRAY **pparray; struct VARIANT *pvarVal; PVOID byref; CHAR cVal; USHORT uiVal; ULONG ulVal; ULONGLONG ullVal; INT intVal; UINT uintVal; struct DECIMAL *pdecVal; CHAR *pcVal; USHORT *puiVal; ULONG *pulVal; ULONGLONG *pullVal; INT *pintVal; UINT *puintVal; struct { PVOID pvRecord; struct IRecordInfo *pRecInfo; }; }; }; DECIMAL decVal; }; };
enum VARENUM { VT_EMPTY, VT_NULL, VT_I2, VT_I4, VT_R4, VT_R8, VT_CY, VT_DATE, VT_BSTR, VT_DISPATCH, VT_ERROR, VT_BOOL, VT_VARIANT, VT_UNKNOWN, VT_DECIMAL, VT_I1 = 0x10, VT_UI1, VT_UI2, VT_UI4, VT_I8, VT_UI8, VT_INT, VT_UINT, VT_VOID, VT_HRESULT, VT_PTR, VT_SAFEARRAY, VT_CARRAY, VT_USERDEFINED, VT_LPSTR, VT_LPWSTR, VT_RECORD = 0x24, VT_INT_PTR, VT_UINT_PTR, VT_FILETIME = 0x40, VT_BLOB, VT_STREAM, VT_STORAGE, VT_STREAMED_OBJECT, VT_STORED_OBJECT, VT_BLOB_OBJECT, VT_CF, VT_CLSID, VT_VERSIONED_STREAM, VT_BSTR_BLOB = 0xfff, VT_VECTOR, VT_ARRAY = 0x2000, VT_BYREF = 0x4000, VT_RESERVED = 0x8000, VT_ILLEGAL = 0xffff, VT_ILLEGALMASKED = 0xfff, VT_TYPEMASK = 0xfff };
struct PROPVARIANT { union { struct { VARTYPE vt; PROPVAR_PAD1 wReserved1; PROPVAR_PAD2 wReserved2; PROPVAR_PAD3 wReserved3; union { CHAR cVal; UCHAR bVal; SHORT iVal; USHORT uiVal; LONG lVal; ULONG ulVal; INT intVal; UINT uintVal; LARGE_INTEGER hVal; ULARGE_INTEGER uhVal; FLOAT fltVal; DOUBLE dblVal; VARIANT_BOOL boolVal; VARIANT_BOOL __OBSOLETE__VARIANT_BOOL; SCODE scode; CY cyVal; DATE date; FILETIME filetime; CLSID *puuid; struct CLIPDATA *pclipdata; BSTR bstrVal; BSTRBLOB bstrblobVal; BLOB blob; LPSTR pszVal; LPWSTR pwszVal; struct IUnknown *punkVal; struct IDispatch *pdispVal; struct IStream *pStream; struct IStorage *pStorage; struct VERSIONEDSTREAM *pVersionedStream; struct SAFEARRAY *parray; CAC cac; CAUB caub; CAI cai; CAUI caui; CAL cal; CAUL caul; CAH cah; CAUH cauh; CAFLT caflt; CADBL cadbl; CABOOL cabool; CASCODE cascode; CACY cacy; CADATE cadate; CAFILETIME cafiletime; CACLSID cauuid; CACLIPDATA caclipdata; CABSTR cabstr; CABSTRBLOB cabstrblob; CALPSTR calpstr; CALPWSTR calpwstr; CAPROPVARIANT capropvar; CHAR *pcVal; UCHAR *pbVal; SHORT *piVal; USHORT *puiVal; LONG *plVal; ULONG *pulVal; INT *pintVal; UINT *puintVal; FLOAT *pfltVal; DOUBLE *pdblVal; VARIANT_BOOL *pboolVal; struct DECIMAL *pdecVal; SCODE *pscode; struct CY *pcyVal; DATE *pdate; BSTR *pbstrVal; struct IUnknown **ppunkVal; struct IDispatch **ppdispVal; struct SAFEARRAY **pparray; struct PROPVARIANT *pvarVal; }; }; DECIMAL decVal; }; };
struct SAFEARRAY { USHORT cDims; USHORT fFeatures; ULONG cbElements; ULONG cLocks; PVOID pvData; SAFEARRAYBOUND rgsabound[1]; };
struct SAFEARRAYBOUND { ULONG cElements; LONG lLbound; };
struct DECIMAL { USHORT wReserved; union { struct { BYTE scale; BYTE sign; }; USHORT signscale; }; ULONG Hi32; union { struct { ULONG Lo32; ULONG Mid32; }; ULONGLONG Lo64; }; };
union CY { struct { ULONG Lo; LONG Hi; }; LONGLONG int64; };
struct DISPPARAMS { struct VARIANT *rgvarg; LONG *rgdispidNamedArgs; UINT cArgs; UINT cNamedArgs; };
struct EXCEPINFO { WORD wCode; WORD wReserved; BSTR bstrSource; BSTR bstrDescription; BSTR bstrHelpFile; DWORD dwHelpContext; PVOID pvReserved; void (*pfnDeferredFillIn)(void); SCODE scode; };
struct TYPEATTR { GUID guid; LCID lcid; DWORD dwReserved; MEMBERID memidConstructor; MEMBERID memidDestructor; LPOLESTR lpstrSchema; ULONG cbSizeInstance; TYPEKIND typekind; WORD cFuncs; WORD cVars; WORD cImplTypes; WORD cbSizeVft; WORD cbAlignment; WORD wTypeFlags; WORD wMajorVerNum; WORD wMinorVerNum; TYPEDESC tdescAlias; IDLDESC idldescType; };
struct FUNCDESC { MEMBERID memid; SCODE *lprgscode; struct ELEMDESC *lprgelemdescParam; FUNCKIND funckind; INVOKEKIND invkind; CALLCONV callconv; SHORT cParams; SHORT cParamsOpt; SHORT oVft; SHORT cScodes; ELEMDESC elemdescFunc; WORD wFuncFlags; };
struct VARDESC { MEMBERID memid; LPOLESTR lpstrSchema; union { ULONG oInst; struct VARIANT *lpvarValue; }; ELEMDESC elemdescVar; WORD wVarFlags; VARKIND varkind; };
struct ELEMDESC { TYPEDESC tdesc; union { IDLDESC idldesc; PARAMDESC paramdesc; }; };
struct TYPEDESC { union { struct TYPEDESC *lptdesc; struct ARRAYDESC *lpadesc; HREFTYPE hreftype; }; VARTYPE vt; };
struct PARAMDESC { struct PARAMDESCEX *pparamdescex; USHORT wParamFlags; };
struct IDLDESC { ULONG_PTR dwReserved; USHORT wIDLFlags; };
struct TLIBATTR { GUID guid; LCID lcid; SYSKIND syskind; WORD wMajorVerNum; WORD wMinorVerNum; WORD wLibFlags; };
struct FORMATETC { CLIPFORMAT cfFormat; struct DVTARGETDEVICE *ptd; DWORD dwAspect; LONG lindex; DWORD tymed; };
typedef uSTGMEDIUM STGMEDIUM;
struct uSTGMEDIUM { DWORD tymed; union { HBITMAP hBitmap; void *hMetaFilePict; HENHMETAFILE hEnhMetaFile; HGLOBAL hGlobal; LPOLESTR lpszFileName; struct IStream *pstm; struct IStorage *pstg; }; struct IUnknown *pUnkForRelease; };
struct STATSTG { LPOLESTR pwcsName; DWORD type; ULARGE_INTEGER cbSize; FILETIME mtime; FILETIME ctime; FILETIME atime; DWORD grfMode; DWORD grfLocksSupported; CLSID clsid; DWORD grfStateBits; DWORD reserved; };
struct PROPERTYKEY { GUID fmtid; DWORD pid; };
struct COAUTHINFO { DWORD dwAuthnSvc; DWORD dwAuthzSvc; LPWSTR pwszServerPrincName; DWORD dwAuthnLevel; DWORD dwImpersonationLevel; struct COAUTHIDENTITY *pAuthIdentityData; DWORD dwCapabilities; };
struct COSERVERINFO { DWORD dwReserved1; LPWSTR pwszName; struct COAUTHINFO *pAuthInfo; DWORD dwReserved2; };
struct MULTI_QI { IID *pIID; struct IUnknown *pItf; HRESULT hr; };
struct BIND_OPTS { DWORD cbStruct; DWORD grfFlags; DWORD grfMode; DWORD dwTickCountDeadline; };
struct CAUUID { ULONG cElems; GUID *pElems; };
struct INTERFACEINFO { struct IUnknown *pUnk; IID iid; WORD wMethod; };
struct DVTARGETDEVICE { DWORD tdSize; OFFSET16(WCHAR[]) tdDriverNameOffset; OFFSET16(WCHAR[]) tdDeviceNameOffset; OFFSET16(WCHAR[]) tdPortNameOffset; OFFSET16(DEVMODEW) tdExtDevmodeOffset; BYTE tdData[1]; };
struct OBJECTDESCRIPTOR { ULONG cbSize; CLSID clsid; DWORD dwDrawAspect; SIZE sizel; POINTL pointl; DWORD dwStatus; DWORD dwFullUserTypeName; DWORD dwSrcOfCopy; };
struct CLIPDATA { ULONG cbSize; LONG ulClipFmt; BYTE *pClipData; };
struct RPC_VERSION { uint16_t MajorVersion; uint16_t MinorVersion; };
struct RPC_SYNTAX_IDENTIFIER { GUID SyntaxGUID; RPC_VERSION SyntaxVersion; };
struct RPC_SERVER_INTERFACE { uint32_t Length; RPC_SYNTAX_IDENTIFIER InterfaceId; RPC_SYNTAX_IDENTIFIER TransferSyntax; struct RPC_DISPATCH_TABLE *DispatchTable; uint32_t RpcProtseqEndpointCount; struct RPC_PROTSEQ_ENDPOINT *RpcProtseqEndpoint; void *DefaultManagerEpv; void *InterpreterInfo; uint32_t Flags; };
struct RPC_CLIENT_INTERFACE { uint32_t Length; RPC_SYNTAX_IDENTIFIER InterfaceId; RPC_SYNTAX_IDENTIFIER TransferSyntax; struct RPC_DISPATCH_TABLE *DispatchTable; uint32_t RpcProtseqEndpointCount; struct RPC_PROTSEQ_ENDPOINT *RpcProtseqEndpoint; ULONG_PTR Reserved; void *InterpreterInfo; uint32_t Flags; };
struct RPC_MESSAGE { void *Handle; uint32_t DataRepresentation; void *Buffer; uint32_t BufferLength; uint32_t ProcNum; struct RPC_SYNTAX_IDENTIFIER *TransferSyntax; void *RpcInterfaceInformation; void *ReservedForRuntime; void *ManagerEpv; void *ImportContext; uint32_t RpcFlags; };
struct RPC_DISPATCH_TABLE { uint32_t DispatchTableCount; void (**DispatchTable)(void); LONG_PTR Reserved; };
struct RPC_PROTSEQ_ENDPOINT { uint8_t *RpcProtocolSequence; uint8_t *Endpoint; };
struct MIDL_STUB_DESC { void *RpcInterfaceInformation; void (*pfnAllocate)(void); void (*pfnFree)(void); union { void **pAutoHandle; void **pPrimitiveHandle; struct GENERIC_BINDING_INFO *pGenericBindingInfo; } IMPLICIT_HANDLE_INFO; void (**apfnNdrRundownRoutines)(void); struct GENERIC_BINDING_ROUTINE_PAIR *aGenericBindingRoutinePairs; void (**apfnExprEval)(void); struct XMIT_ROUTINE_QUINTUPLE *aXmitQuintuple; uint8_t *pFormatTypes; int32_t fCheckBounds; uint32_t Version; struct MALLOC_FREE_STRUCT *pMallocFreeStruct; int32_t MIDLVersion; struct COMM_FAULT_OFFSETS *CommFaultOffsets; struct USER_MARSHAL_ROUTINE_QUADRUPLE *aUserMarshalQuadruple; void (**NotifyRoutineTable)(void); ULONG_PTR mFlags; struct NDR_CS_ROUTINES *CsRoutineTables; void *ProxyServerInfo; struct NDR_EXPR_DESC *pExprInfo; };
struct MIDL_SERVER_INFO { struct MIDL_STUB_DESC *pStubDesc; void (**DispatchTable)(void); uint8_t *ProcString; uint16_t *FmtStringOffset; void (**ThunkTable)(void); struct RPC_SYNTAX_IDENTIFIER *pTransferSyntax; ULONG_PTR nCount; struct MIDL_SYNTAX_INFO *pSyntaxInfo; };
struct MIDL_STUBLESS_PROXY_INFO { struct MIDL_STUB_DESC *pStubDesc; uint8_t *ProcFormatString; uint16_t *FormatStringOffset; struct RPC_SYNTAX_IDENTIFIER *pTransferSyntax; ULONG_PTR nCount; struct MIDL_SYNTAX_INFO *pSyntaxInfo; };
struct GENERIC_BINDING_ROUTINE_PAIR { GENERIC_BINDING_ROUTINE pfnBind; GENERIC_UNBIND_ROUTINE pfnUnbind; };
struct IUnknownVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); };
struct IClassFactoryVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*CreateInstance)(void); void (*LockServer)(void); };
struct IDispatchVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*GetTypeInfoCount)(void); void (*GetTypeInfo)(void); void (*GetIDsOfNames)(void); void (*Invoke)(void); };
struct ITypeInfoVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*GetTypeAttr)(void); void (*GetTypeComp)(void); void (*GetFuncDesc)(void); void (*GetVarDesc)(void); void (*GetNames)(void); void (*GetRefTypeOfImplType)(void); void (*GetImplTypeFlags)(void); void (*GetIDsOfNames)(void); void (*Invoke)(void); void (*GetDocumentation)(void); void (*GetDllEntry)(void); void (*GetRefTypeInfo)(void); void (*AddressOfMember)(void); void (*CreateInstance)(void); void (*GetMops)(void); void (*GetContainingTypeLib)(void); void (*ReleaseTypeAttr)(void); void (*ReleaseFuncDesc)(void); void (*ReleaseVarDesc)(void); };
struct ITypeLibVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*GetTypeInfoCount)(void); void (*GetTypeInfo)(void); void (*GetTypeInfoType)(void); void (*GetTypeInfoOfGuid)(void); void (*GetLibAttr)(void); void (*GetTypeComp)(void); void (*GetDocumentation)(void); void (*IsName)(void); void (*FindName)(void); void (*ReleaseTLibAttr)(void); };
struct IStreamVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*Read)(void); void (*Write)(void); void (*Seek)(void); void (*SetSize)(void); void (*CopyTo)(void); void (*Commit)(void); void (*Revert)(void); void (*LockRegion)(void); void (*UnlockRegion)(void); void (*Stat)(void); void (*Clone)(void); };
struct ISequentialStreamVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*Read)(void); void (*Write)(void); };
struct IStorageVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*CreateStream)(void); void (*OpenStream)(void); void (*CreateStorage)(void); void (*OpenStorage)(void); void (*CopyTo)(void); void (*MoveElementTo)(void); void (*Commit)(void); void (*Revert)(void); void (*EnumElements)(void); void (*DestroyElement)(void); void (*RenameElement)(void); void (*SetElementTimes)(void); void (*SetClass)(void); void (*SetStateBits)(void); void (*Stat)(void); };
struct IMallocVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*Alloc)(void); void (*Realloc)(void); void (*Free)(void); void (*GetSize)(void); void (*DidAlloc)(void); void (*HeapMinimize)(void); };
struct IMonikerVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*GetClassID)(void); void (*IsDirty)(void); void (*Load)(void); void (*Save)(void); void (*GetSizeMax)(void); void (*BindToObject)(void); void (*BindToStorage)(void); void (*Reduce)(void); void (*ComposeWith)(void); void (*Enum)(void); void (*IsEqual)(void); void (*Hash)(void); void (*IsRunning)(void); void (*GetTimeOfLastChange)(void); void (*Inverse)(void); void (*CommonPrefixWith)(void); void (*RelativePathTo)(void); void (*GetDisplayName)(void); void (*ParseDisplayName)(void); void (*IsSystemMoniker)(void); };
struct IPersistVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*GetClassID)(void); };
struct IPersistFileVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*GetClassID)(void); void (*IsDirty)(void); void (*Load)(void); void (*Save)(void); void (*SaveCompleted)(void); void (*GetCurFile)(void); };
struct IPersistStreamVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*GetClassID)(void); void (*IsDirty)(void); void (*Load)(void); void (*Save)(void); void (*GetSizeMax)(void); };
struct IDataObjectVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*GetData)(void); void (*GetDataHere)(void); void (*QueryGetData)(void); void (*GetCanonicalFormatEtc)(void); void (*SetData)(void); void (*EnumFormatEtc)(void); void (*DAdvise)(void); void (*DUnadvise)(void); void (*EnumDAdvise)(void); };
struct IDropTargetVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*DragEnter)(void); void (*DragOver)(void); void (*DragLeave)(void); void (*Drop)(void); };
struct IConnectionPointVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*GetConnectionInterface)(void); void (*GetConnectionPointContainer)(void); void (*Advise)(void); void (*Unadvise)(void); void (*EnumConnections)(void); };
struct IConnectionPointContainerVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*EnumConnectionPoints)(void); void (*FindConnectionPoint)(void); };
struct IEnumVARIANTVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*Next)(void); void (*Skip)(void); void (*Reset)(void); void (*Clone)(void); };
struct IErrorInfoVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*GetGUID)(void); void (*GetSource)(void); void (*GetDescription)(void); void (*GetHelpFile)(void); void (*GetHelpContext)(void); };
struct ISupportErrorInfoVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*InterfaceSupportsErrorInfo)(void); };
struct IMarshalVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*GetUnmarshalClass)(void); void (*GetMarshalSizeMax)(void); void (*MarshalInterface)(void); void (*UnmarshalInterface)(void); void (*ReleaseMarshalData)(void); void (*DisconnectObject)(void); };
struct IRunningObjectTableVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*Register)(void); void (*Revoke)(void); void (*IsRunning)(void); void (*GetObjectA)(void); void (*NoteChangeTime)(void); void (*GetTimeOfLastChange)(void); void (*EnumRunning)(void); };
struct IShellFolderVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*ParseDisplayName)(void); void (*EnumObjects)(void); void (*BindToObject)(void); void (*BindToStorage)(void); void (*CompareIDs)(void); void (*CreateViewObject)(void); void (*GetAttributesOf)(void); void (*GetUIObjectOf)(void); void (*GetDisplayNameOf)(void); void (*SetNameOf)(void); };
struct IShellLinkWVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*GetPath)(void); void (*GetIDList)(void); void (*SetIDList)(void); void (*GetDescription)(void); void (*SetDescription)(void); void (*GetWorkingDirectory)(void); void (*SetWorkingDirectory)(void); void (*GetArguments)(void); void (*SetArguments)(void); void (*GetHotkey)(void); void (*SetHotkey)(void); void (*GetShowCmd)(void); void (*SetShowCmd)(void); void (*GetIconLocation)(void); void (*SetIconLocation)(void); void (*SetRelativePath)(void); void (*Resolve)(void); void (*SetPath)(void); };
struct IContextMenuVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*QueryContextMenu)(void); void (*InvokeCommand)(void); void (*GetCommandString)(void); };
struct IShellExtInitVtbl { void (*QueryInterface)(void); void (*AddRef)(void); void (*Release)(void); void (*Initialize)(void); };
#ifdef _WIN64
struct TBBUTTON { int32_t iBitmap; int32_t idCommand; BYTE fsState; BYTE fsStyle; BYTE bReserved[6]; DWORD_PTR dwData; INT_PTR iString; };
#else
struct TBBUTTON { int32_t iBitmap; int32_t idCommand; BYTE fsState; BYTE fsStyle; BYTE bReserved[2]; DWORD_PTR dwData; INT_PTR iString; };
#endif
struct DelayLoadProc { BOOL fImportByName; union { LPCSTR szProcName; DWORD dwOrdinal; }; };
#ifdef _WIN64
typedef void (*PEXCEPTION_ROUTINE)(void);
#endif
#ifdef _WIN64
struct UNWIND_HISTORY_TABLE_ENTRY { ULONG_PTR ImageBase; RUNTIME_FUNCTION *FunctionEntry; };
#endif
typedef DWORD TP_VERSION;
typedef void (*PTP_CLEANUP_GROUP_CANCEL_CALLBACK)(void);
typedef void (*PTP_SIMPLE_CALLBACK)(void);
enum TP_CALLBACK_PRIORITY { TP_CALLBACK_PRIORITY_HIGH, TP_CALLBACK_PRIORITY_NORMAL, TP_CALLBACK_PRIORITY_LOW, TP_CALLBACK_PRIORITY_INVALID, TP_CALLBACK_PRIORITY_COUNT = 3 };
enum TOKEN_TYPE { TokenPrimary = 1, TokenImpersonation };
enum SECURITY_IMPERSONATION_LEVEL { SecurityAnonymous, SecurityIdentification, SecurityImpersonation, SecurityDelegation };
typedef BOOLEAN SECURITY_CONTEXT_TRACKING_MODE;
enum ACCESS_MODE { NOT_USED_ACCESS, GRANT_ACCESS, SET_ACCESS, DENY_ACCESS, REVOKE_ACCESS, SET_AUDIT_SUCCESS, SET_AUDIT_FAILURE };
enum MULTIPLE_TRUSTEE_OPERATION { NO_MULTIPLE_TRUSTEE, TRUSTEE_IS_IMPERSONATE };
enum TRUSTEE_FORM { TRUSTEE_IS_SID, TRUSTEE_IS_NAME, TRUSTEE_BAD_FORM, TRUSTEE_IS_OBJECTS_AND_SID, TRUSTEE_IS_OBJECTS_AND_NAME };
enum TRUSTEE_TYPE { TRUSTEE_IS_UNKNOWN, TRUSTEE_IS_USER, TRUSTEE_IS_GROUP, TRUSTEE_IS_DOMAIN, TRUSTEE_IS_ALIAS, TRUSTEE_IS_WELL_KNOWN_GROUP, TRUSTEE_IS_DELETED, TRUSTEE_IS_INVALID, TRUSTEE_IS_COMPUTER };
#ifdef _WIN64
union PSAPI_WORKING_SET_EX_BLOCK { ULONG_PTR Flags; union { struct { ULONG_PTR Valid : 1; ULONG_PTR ShareCount : 3; ULONG_PTR Win32Protection : 11; ULONG_PTR Shared : 1; ULONG_PTR Node : 6; ULONG_PTR Locked : 1; ULONG_PTR LargePage : 1; ULONG_PTR Reserved : 7; ULONG_PTR Bad : 1; ULONG_PTR ReservedUlong : 32; }; struct { ULONG_PTR Valid : 1; ULONG_PTR Reserved0 : 14; ULONG_PTR Shared : 1; ULONG_PTR Reserved1 : 15; ULONG_PTR Bad : 1; ULONG_PTR ReservedUlong : 32; } Invalid; }; };
#else
union PSAPI_WORKING_SET_EX_BLOCK { ULONG_PTR Flags; union { struct { ULONG_PTR Valid : 1; ULONG_PTR ShareCount : 3; ULONG_PTR Win32Protection : 11; ULONG_PTR Shared : 1; ULONG_PTR Node : 6; ULONG_PTR Locked : 1; ULONG_PTR LargePage : 1; ULONG_PTR Reserved : 7; ULONG_PTR Bad : 1; }; struct { ULONG_PTR Valid : 1; ULONG_PTR Reserved0 : 14; ULONG_PTR Shared : 1; ULONG_PTR Reserved1 : 15; ULONG_PTR Bad : 1; } Invalid; }; };
#endif
typedef void (*LPSERVICE_MAIN_FUNCTIONA)(void);
typedef void (*LPSERVICE_MAIN_FUNCTIONW)(void);
enum SC_ACTION_TYPE { SC_ACTION_NONE, SC_ACTION_RESTART, SC_ACTION_REBOOT, SC_ACTION_RUN_COMMAND, SC_ACTION_OWN_RESTART };
typedef void (*PFN_SC_NOTIFY_CALLBACK)(void);
struct WINDOW_BUFFER_SIZE_RECORD { COORD dwSize; };
struct MENU_EVENT_RECORD { UINT dwCommandId; };
struct FOCUS_EVENT_RECORD { BOOL bSetFocus; };
struct EXIT_THREAD_DEBUG_INFO { DWORD dwExitCode; };
struct EXIT_PROCESS_DEBUG_INFO { DWORD dwExitCode; };
struct UNLOAD_DLL_DEBUG_INFO { LPVOID lpBaseOfDll; };
struct RIP_INFO { DWORD dwError; DWORD dwType; };
struct FILE_ID_128 { BYTE Identifier[16]; };
struct ACTCTX_SECTION_KEYED_DATA_ASSEMBLY_METADATA { PVOID lpInformation; PVOID lpSectionBase; ULONG ulSectionLength; PVOID lpSectionGlobalDataBase; ULONG ulSectionGlobalDataLength; };
enum LOGICAL_PROCESSOR_RELATIONSHIP { RelationProcessorCore, RelationNumaNode, RelationCache, RelationProcessorPackage, RelationGroup, RelationProcessorDie, RelationNumaNodeEx, RelationProcessorModule, RelationProcessorSharedComputeUnit, RelationAll = 0xffff };
struct PROCESSOR_RELATIONSHIP { BYTE Flags; BYTE EfficiencyClass; WORD RelativePerformance; WORD RelativeEfficiency; BYTE Reserved[16]; WORD GroupCount; GROUP_AFFINITY GroupMask[1]; };
struct NUMA_NODE_RELATIONSHIP { DWORD NodeNumber; BYTE Reserved[18]; WORD GroupCount; union { GROUP_AFFINITY GroupMask; GROUP_AFFINITY GroupMasks[1]; }; };
struct CACHE_RELATIONSHIP { BYTE Level; BYTE Associativity; WORD LineSize; DWORD CacheSize; PROCESSOR_CACHE_TYPE Type; BYTE Reserved[18]; WORD GroupCount; union { GROUP_AFFINITY GroupMask; GROUP_AFFINITY GroupMasks[1]; }; };
struct GROUP_RELATIONSHIP { WORD MaximumGroupCount; WORD ActiveGroupCount; BYTE Reserved[20]; PROCESSOR_GROUP_INFO GroupInfo[1]; };
struct SHARED_COMPUTE_UNIT_RELATIONSHIP { DWORD Type; DWORD ComputeUnitCount; BYTE Reserved[14]; WORD GroupCount; GROUP_AFFINITY GroupMasks[1]; };
enum PROCESSOR_CACHE_TYPE { CacheUnified, CacheInstruction, CacheData, CacheTrace, CacheUnknown };
enum MEDIA_TYPE { Unknown, F5_1Pt2_512, F3_1Pt44_512, F3_2Pt88_512, F3_20Pt8_512, F3_720_512, F5_360_512, F5_320_512, F5_320_1024, F5_180_512, F5_160_512, RemovableMedia, FixedMedia, F3_120M_512, F3_640_512, F5_640_512, F5_720_512, F3_1Pt2_512, F3_1Pt23_1024, F5_1Pt23_1024, F3_128Mb_512, F3_230Mb_512, F8_256_128, F3_200Mb_512, F3_240M_512, F3_32M_512 };
enum PARTITION_STYLE { PARTITION_STYLE_MBR, PARTITION_STYLE_GPT, PARTITION_STYLE_RAW };
struct PARTITION_INFORMATION_MBR { BYTE PartitionType; BOOLEAN BootIndicator; BOOLEAN RecognizedPartition; DWORD HiddenSectors; GUID PartitionId; };
struct PARTITION_INFORMATION_GPT { GUID PartitionType; GUID PartitionId; DWORD64 Attributes; WCHAR Name[36]; };
struct DRIVE_LAYOUT_INFORMATION_MBR { DWORD Signature; DWORD CheckSum; };
struct DRIVE_LAYOUT_INFORMATION_GPT { GUID DiskId; LARGE_INTEGER StartingUsableOffset; LARGE_INTEGER UsableLength; DWORD MaxPartitionCount; };
enum STORAGE_BUS_TYPE { BusTypeUnknown, BusTypeScsi, BusTypeAtapi, BusTypeAta, BusType1394, BusTypeSsa, BusTypeFibre, BusTypeUsb, BusTypeRAID, BusTypeiScsi, BusTypeSas, BusTypeSata, BusTypeSd, BusTypeMmc, BusTypeVirtual, BusTypeFileBackedVirtual, BusTypeSpaces, BusTypeNvme, BusTypeSCM, BusTypeUfs, BusTypeNvmeof, BusTypeMax, BusTypeMaxReserved = 0x7f };
enum STORAGE_PROPERTY_ID { StorageDeviceProperty, StorageAdapterProperty, StorageDeviceIdProperty, StorageDeviceUniqueIdProperty, StorageDeviceWriteCacheProperty, StorageMiniportProperty, StorageAccessAlignmentProperty, StorageDeviceSeekPenaltyProperty, StorageDeviceTrimProperty, StorageDeviceWriteAggregationProperty, StorageDeviceDeviceTelemetryProperty, StorageDeviceLBProvisioningProperty, StorageDevicePowerProperty, StorageDeviceCopyOffloadProperty, StorageDeviceResiliencyProperty, StorageDeviceMediumProductType, StorageAdapterRpmbProperty, StorageAdapterCryptoProperty, StorageDeviceIoCapabilityProperty = 0x30, StorageAdapterProtocolSpecificProperty, StorageDeviceProtocolSpecificProperty, StorageAdapterTemperatureProperty, StorageDeviceTemperatureProperty, StorageAdapterPhysicalTopologyProperty, StorageDevicePhysicalTopologyProperty, StorageDeviceAttributesProperty, StorageDeviceManagementStatus, StorageAdapterSerialNumberProperty, StorageDeviceLocationProperty, StorageDeviceNumaProperty, StorageDeviceZonedDeviceProperty, StorageDeviceUnsafeShutdownCount, StorageDeviceEnduranceProperty, StorageDeviceLedStateProperty, StorageDeviceSelfEncryptionProperty, StorageFruIdProperty, StorageStackProperty, StorageAdapterProtocolSpecificPropertyEx, StorageDeviceProtocolSpecificPropertyEx, StorageHwCryptoProperty };
enum STORAGE_QUERY_TYPE { PropertyStandardQuery, PropertyExistsQuery, PropertyMaskQuery, PropertyQueryMaxDefined };
struct DISK_EXTENT { DWORD DiskNumber; LARGE_INTEGER StartingOffset; LARGE_INTEGER ExtentLength; };
typedef LONGLONG USN;
struct CIEXYZ { FXPT2DOT30 ciexyzX; FXPT2DOT30 ciexyzY; FXPT2DOT30 ciexyzZ; };
struct RAWHID { DWORD dwSizeHid; DWORD dwCount; BYTE bRawData[1]; };
struct RID_DEVICE_INFO_MOUSE { DWORD dwId; DWORD dwNumberOfButtons; DWORD dwSampleRate; BOOL fHasHorizontalWheel; };
struct RID_DEVICE_INFO_KEYBOARD { DWORD dwType; DWORD dwSubType; DWORD dwKeyboardMode; DWORD dwNumberOfFunctionKeys; DWORD dwNumberOfIndicators; DWORD dwNumberOfKeysTotal; };
struct RID_DEVICE_INFO_HID { DWORD dwVendorId; DWORD dwProductId; DWORD dwVersionNumber; USHORT usUsagePage; USHORT usUsage; };
struct POINTL { LONG x; LONG y; };
typedef void (*MSGBOXCALLBACK)(void);
typedef WORD FILEOP_FLAGS;
typedef void (*BFFCALLBACK)(void);
typedef void (*LPOFNHOOKPROC)(void);
typedef void (*LPCCHOOKPROC)(void);
struct RECTL { LONG left; LONG top; LONG right; LONG bottom; };
struct SCOPE_ID { union { struct { ULONG Zone : 28; ULONG Level : 4; }; ULONG Value; }; };
struct WSAPROTOCOLCHAIN { int32_t ChainLen; DWORD ChainEntries[7]; };
struct IP_ADDRESS_STRING { char String[16]; };
typedef NET_IFINDEX IF_INDEX;
typedef ULONG IFTYPE;
enum IF_OPER_STATUS { IfOperStatusUp = 1, IfOperStatusDown, IfOperStatusTesting, IfOperStatusUnknown, IfOperStatusDormant, IfOperStatusNotPresent, IfOperStatusLowerLayerDown };
union NET_LUID_LH { ULONG64 Value; struct { ULONG64 Reserved : 24; ULONG64 NetLuidIndex : 24; ULONG64 IfType : 16; } Info; };
typedef UINT32 NET_IF_COMPARTMENT_ID;
enum NET_IF_CONNECTION_TYPE { NET_IF_CONNECTION_DEDICATED = 1, NET_IF_CONNECTION_PASSIVE, NET_IF_CONNECTION_DEMAND, NET_IF_CONNECTION_MAXIMUM };
enum TUNNEL_TYPE { TUNNEL_TYPE_NONE, TUNNEL_TYPE_OTHER, TUNNEL_TYPE_DIRECT, TUNNEL_TYPE_6TO4 = 0xb, TUNNEL_TYPE_ISATAP = 0xd, TUNNEL_TYPE_TEREDO, TUNNEL_TYPE_IPHTTPS };
enum NL_PREFIX_ORIGIN { IpPrefixOriginOther, IpPrefixOriginManual, IpPrefixOriginWellKnown, IpPrefixOriginDhcp, IpPrefixOriginRouterAdvertisement, IpPrefixOriginUnchanged = 0x10 };
enum NL_SUFFIX_ORIGIN { NlsoOther, NlsoManual, NlsoWellKnown, NlsoDhcp, NlsoLinkLayerAddress, NlsoRandom, IpSuffixOriginOther = 0, IpSuffixOriginManual, IpSuffixOriginWellKnown, IpSuffixOriginDhcp, IpSuffixOriginLinkLayerAddress, IpSuffixOriginRandom, IpSuffixOriginUnchanged = 0x10 };
enum NL_DAD_STATE { NldsInvalid, NldsTentative, NldsDuplicate, NldsDeprecated, NldsPreferred, IpDadStateInvalid = 0, IpDadStateTentative, IpDadStateDuplicate, IpDadStateDeprecated, IpDadStatePreferred };
enum MIB_TCP_STATE { MIB_TCP_STATE_CLOSED = 1, MIB_TCP_STATE_LISTEN, MIB_TCP_STATE_SYN_SENT, MIB_TCP_STATE_SYN_RCVD, MIB_TCP_STATE_ESTAB, MIB_TCP_STATE_FIN_WAIT1, MIB_TCP_STATE_FIN_WAIT2, MIB_TCP_STATE_CLOSE_WAIT, MIB_TCP_STATE_CLOSING, MIB_TCP_STATE_LAST_ACK, MIB_TCP_STATE_TIME_WAIT, MIB_TCP_STATE_DELETE_TCB, MIB_TCP_STATE_RESERVED = 0x64 };
enum MIB_IPFORWARD_TYPE { MIB_IPROUTE_TYPE_OTHER = 1, MIB_IPROUTE_TYPE_INVALID, MIB_IPROUTE_TYPE_DIRECT, MIB_IPROUTE_TYPE_INDIRECT };
enum NL_ROUTE_PROTOCOL { RouteProtocolOther = 1, RouteProtocolLocal, RouteProtocolNetMgmt, RouteProtocolIcmp, RouteProtocolEgp, RouteProtocolGgp, RouteProtocolHello, RouteProtocolRip, RouteProtocolIsIs, RouteProtocolEsIs, RouteProtocolCisco, RouteProtocolBbn, RouteProtocolOspf, RouteProtocolBgp, RouteProtocolIdpr, RouteProtocolEigrp, RouteProtocolDvmrp, RouteProtocolRpl, RouteProtocolDhcp, MIB_IPPROTO_OTHER = 1, PROTO_IP_OTHER = 1, MIB_IPPROTO_LOCAL, PROTO_IP_LOCAL = 2, MIB_IPPROTO_NETMGMT, PROTO_IP_NETMGMT = 3, MIB_IPPROTO_ICMP, PROTO_IP_ICMP = 4, MIB_IPPROTO_EGP, PROTO_IP_EGP = 5, MIB_IPPROTO_GGP, PROTO_IP_GGP = 6, MIB_IPPROTO_HELLO, PROTO_IP_HELLO = 7, MIB_IPPROTO_RIP, PROTO_IP_RIP = 8, MIB_IPPROTO_IS_IS, PROTO_IP_IS_IS = 9, MIB_IPPROTO_ES_IS, PROTO_IP_ES_IS = 0xa, MIB_IPPROTO_CISCO, PROTO_IP_CISCO = 0xb, MIB_IPPROTO_BBN, PROTO_IP_BBN = 0xc, MIB_IPPROTO_OSPF, PROTO_IP_OSPF = 0xd, MIB_IPPROTO_BGP, PROTO_IP_BGP = 0xe, MIB_IPPROTO_IDPR, PROTO_IP_IDPR = 0xf, MIB_IPPROTO_EIGRP, PROTO_IP_EIGRP = 0x10, MIB_IPPROTO_DVMRP, PROTO_IP_DVMRP = 0x11, MIB_IPPROTO_RPL, PROTO_IP_RPL = 0x12, MIB_IPPROTO_DHCP, PROTO_IP_DHCP = 0x13, MIB_IPPROTO_NT_AUTOSTATIC = 0x2712, PROTO_IP_NT_AUTOSTATIC = 0x2712, MIB_IPPROTO_NT_STATIC = 0x2716, PROTO_IP_NT_STATIC = 0x2716, MIB_IPPROTO_NT_STATIC_NON_DOD, PROTO_IP_NT_STATIC_NON_DOD = 0x2717 };
enum INTERNAL_IF_OPER_STATUS { IF_OPER_STATUS_NON_OPERATIONAL, IF_OPER_STATUS_UNREACHABLE, IF_OPER_STATUS_DISCONNECTED, IF_OPER_STATUS_CONNECTING, IF_OPER_STATUS_CONNECTED, IF_OPER_STATUS_OPERATIONAL };
struct CERT_USAGE_MATCH { DWORD dwType; CTL_USAGE Usage; };
struct CRYPT_ATTRIBUTES { DWORD cAttr; struct CRYPT_ATTRIBUTE *rgAttr; };
typedef uint32_t ALG_ID;
enum HASHALGORITHM_ENUM { DSA_HASH_ALGORITHM_SHA1, DSA_HASH_ALGORITHM_SHA256, DSA_HASH_ALGORITHM_SHA512 };
enum DSAFIPSVERSION_ENUM { DSA_FIPS186_2, DSA_FIPS186_3 };
struct CRYPT_ATTRIBUTE_TYPE_VALUE { LPSTR pszObjId; CRYPT_INTEGER_BLOB Value; };
enum MINIDUMP_STREAM_TYPE { UnusedStream, ReservedStream0, ReservedStream1, ThreadListStream, ModuleListStream, MemoryListStream, ExceptionStream, SystemInfoStream, ThreadExListStream, Memory64ListStream, CommentStreamA, CommentStreamW, HandleDataStream, FunctionTableStream, UnloadedModuleListStream, MiscInfoStream, MemoryInfoListStream, ThreadInfoListStream, HandleOperationListStream, TokenStream, JavaScriptDataStream, SystemMemoryInfoStream, ProcessVmCountersStream, IptTraceStream, ThreadNamesStream, CompressedMemoryStream, CompressedMemoryStreamSQL = 0x7000, ceStreamNull = 0x8000, ceStreamSystemInfo, ceStreamException, ceStreamModuleList, ceStreamProcessList, ceStreamThreadList, ceStreamThreadContextList, ceStreamThreadCallStackList, ceStreamMemoryVirtualList, ceStreamMemoryPhysicalList, ceStreamBucketParameters, ceStreamProcessModuleMap, ceStreamDiagnosisList, LastReservedStream = 0xffff };
#pragma pack(push, 4)
union CPU_INFORMATION { struct { ULONG32 VendorId[3]; ULONG32 VersionInformation; ULONG32 FeatureInformation; ULONG32 AMDExtendedCpuFeatures; } X86CpuInfo; struct { ULONG64 ProcessorFeatures[2]; } OtherCpuInfo; };
#pragma pack(pop)
#pragma pack(push, 4)
struct XSTATE_CONFIG_FEATURE_MSC_INFO { ULONG32 SizeOfInfo; ULONG32 ContextSize; ULONG64 EnabledFeatures; XSTATE_FEATURE Features[64]; };
#pragma pack(pop)
#pragma pack(push, 4)
struct MINIDUMP_SYSTEM_BASIC_INFORMATION { ULONG TimerResolution; ULONG PageSize; ULONG NumberOfPhysicalPages; ULONG LowestPhysicalPageNumber; ULONG HighestPhysicalPageNumber; ULONG AllocationGranularity; ULONG64 MinimumUserModeAddress; ULONG64 MaximumUserModeAddress; ULONG64 ActiveProcessorsAffinityMask; ULONG NumberOfProcessors; };
#pragma pack(pop)
#pragma pack(push, 4)
struct MINIDUMP_SYSTEM_FILECACHE_INFORMATION { ULONG64 CurrentSize; ULONG64 PeakSize; ULONG PageFaultCount; ULONG64 MinimumWorkingSet; ULONG64 MaximumWorkingSet; ULONG64 CurrentSizeIncludingTransitionInPages; ULONG64 PeakSizeIncludingTransitionInPages; ULONG TransitionRePurposeCount; ULONG Flags; };
#pragma pack(pop)
#pragma pack(push, 4)
struct MINIDUMP_SYSTEM_BASIC_PERFORMANCE_INFORMATION { ULONG64 AvailablePages; ULONG64 CommittedPages; ULONG64 CommitLimit; ULONG64 PeakCommitment; };
#pragma pack(pop)
#pragma pack(push, 4)
struct MINIDUMP_SYSTEM_PERFORMANCE_INFORMATION { ULONG64 IdleProcessTime; ULONG64 IoReadTransferCount; ULONG64 IoWriteTransferCount; ULONG64 IoOtherTransferCount; ULONG IoReadOperationCount; ULONG IoWriteOperationCount; ULONG IoOtherOperationCount; ULONG AvailablePages; ULONG CommittedPages; ULONG CommitLimit; ULONG PeakCommitment; ULONG PageFaultCount; ULONG CopyOnWriteCount; ULONG TransitionCount; ULONG CacheTransitionCount; ULONG DemandZeroCount; ULONG PageReadCount; ULONG PageReadIoCount; ULONG CacheReadCount; ULONG CacheIoCount; ULONG DirtyPagesWriteCount; ULONG DirtyWriteIoCount; ULONG MappedPagesWriteCount; ULONG MappedWriteIoCount; ULONG PagedPoolPages; ULONG NonPagedPoolPages; ULONG PagedPoolAllocs; ULONG PagedPoolFrees; ULONG NonPagedPoolAllocs; ULONG NonPagedPoolFrees; ULONG FreeSystemPtes; ULONG ResidentSystemCodePage; ULONG TotalSystemDriverPages; ULONG TotalSystemCodePages; ULONG NonPagedPoolLookasideHits; ULONG PagedPoolLookasideHits; ULONG AvailablePagedPoolPages; ULONG ResidentSystemCachePage; ULONG ResidentPagedPoolPage; ULONG ResidentSystemDriverPage; ULONG CcFastReadNoWait; ULONG CcFastReadWait; ULONG CcFastReadResourceMiss; ULONG CcFastReadNotPossible; ULONG CcFastMdlReadNoWait; ULONG CcFastMdlReadWait; ULONG CcFastMdlReadResourceMiss; ULONG CcFastMdlReadNotPossible; ULONG CcMapDataNoWait; ULONG CcMapDataWait; ULONG CcMapDataNoWaitMiss; ULONG CcMapDataWaitMiss; ULONG CcPinMappedDataCount; ULONG CcPinReadNoWait; ULONG CcPinReadWait; ULONG CcPinReadNoWaitMiss; ULONG CcPinReadWaitMiss; ULONG CcCopyReadNoWait; ULONG CcCopyReadWait; ULONG CcCopyReadNoWaitMiss; ULONG CcCopyReadWaitMiss; ULONG CcMdlReadNoWait; ULONG CcMdlReadWait; ULONG CcMdlReadNoWaitMiss; ULONG CcMdlReadWaitMiss; ULONG CcReadAheadIos; ULONG CcLazyWriteIos; ULONG CcLazyWritePages; ULONG CcDataFlushes; ULONG CcDataPages; ULONG ContextSwitches; ULONG FirstLevelTbFills; ULONG SecondLevelTbFills; ULONG SystemCalls; ULONG64 CcTotalDirtyPages; ULONG64 CcDirtyPageThreshold; LONG64 ResidentAvailablePages; ULONG64 SharedCommittedPages; };
#pragma pack(pop)
#ifdef _WIN64
#pragma pack(push, 4)
struct __declspec(align(16)) MINIDUMP_THREAD_CALLBACK { ULONG ThreadId; HANDLE ThreadHandle; CONTEXT Context; ULONG SizeOfContext; ULONG64 StackBase; ULONG64 StackEnd; };
#pragma pack(pop)
#else
#pragma pack(push, 4)
struct MINIDUMP_THREAD_CALLBACK { ULONG ThreadId; HANDLE ThreadHandle; CONTEXT Context; ULONG SizeOfContext; ULONG64 StackBase; ULONG64 StackEnd; };
#pragma pack(pop)
#endif
#ifdef _WIN64
#pragma pack(push, 4)
struct __declspec(align(16)) MINIDUMP_THREAD_EX_CALLBACK { ULONG ThreadId; HANDLE ThreadHandle; CONTEXT Context; ULONG SizeOfContext; ULONG64 StackBase; ULONG64 StackEnd; ULONG64 BackingStoreBase; ULONG64 BackingStoreEnd; };
#pragma pack(pop)
#else
#pragma pack(push, 4)
struct MINIDUMP_THREAD_EX_CALLBACK { ULONG ThreadId; HANDLE ThreadHandle; CONTEXT Context; ULONG SizeOfContext; ULONG64 StackBase; ULONG64 StackEnd; ULONG64 BackingStoreBase; ULONG64 BackingStoreEnd; };
#pragma pack(pop)
#endif
#pragma pack(push, 4)
struct MINIDUMP_MODULE_CALLBACK { PWCHAR FullPath; ULONG64 BaseOfImage; ULONG SizeOfImage; ULONG CheckSum; time32_t TimeDateStamp; VS_FIXEDFILEINFO VersionInfo; PVOID CvRecord; ULONG SizeOfCvRecord; PVOID MiscRecord; ULONG SizeOfMiscRecord; };
#pragma pack(pop)
struct MINIDUMP_INCLUDE_THREAD_CALLBACK { ULONG ThreadId; };
#pragma pack(push, 4)
struct MINIDUMP_INCLUDE_MODULE_CALLBACK { ULONG64 BaseOfImage; };
#pragma pack(pop)
#pragma pack(push, 4)
struct MINIDUMP_IO_CALLBACK { HANDLE Handle; ULONG64 Offset; PVOID Buffer; ULONG BufferBytes; };
#pragma pack(pop)
#pragma pack(push, 4)
struct MINIDUMP_READ_MEMORY_FAILURE_CALLBACK { ULONG64 Offset; ULONG Bytes; HRESULT FailureStatus; };
#pragma pack(pop)
#pragma pack(push, 4)
struct MINIDUMP_VM_QUERY_CALLBACK { ULONG64 Offset; };
#pragma pack(pop)
#pragma pack(push, 4)
struct MINIDUMP_VM_PRE_READ_CALLBACK { ULONG64 Offset; PVOID Buffer; ULONG Size; };
#pragma pack(pop)
#pragma pack(push, 4)
struct MINIDUMP_VM_POST_READ_CALLBACK { ULONG64 Offset; PVOID Buffer; ULONG Size; ULONG Completed; HRESULT Status; };
#pragma pack(pop)
#pragma pack(push, 4)
struct MINIDUMP_COMPRESSED_MEMORY_STREAM_FINISH_CALLBACK { ULONG64 CompressedStreamSize; ULONG32 StreamCompressionRate; };
#pragma pack(pop)
#ifdef _WIN64
#pragma pack(push, 4)
struct MINIDUMP_COMPRESSED_MEMORY_STREAM_START_CALLBACK { ULONG MaxParallelism; ULONG MaxTransferSize; struct NUMA_NODE_RELATIONSHIP *NumaNodeInfoArray; ULONG NumaNodeInfoArraySize; ULONG Reserved; };
#pragma pack(pop)
#else
struct MINIDUMP_COMPRESSED_MEMORY_STREAM_START_CALLBACK { ULONG MaxParallelism; ULONG MaxTransferSize; struct NUMA_NODE_RELATIONSHIP *NumaNodeInfoArray; ULONG NumaNodeInfoArraySize; ULONG Reserved; };
#endif
enum ADDRESS_MODE { AddrMode1616, AddrMode1632, AddrModeReal, AddrModeFlat };
enum SYM_TYPE { SymNone, SymCoff, SymCv, SymPdb, SymExport, SymDeferred, SymSym, SymDia, SymVirtual, NumSymTypes };
typedef void (*PEVENT_TRACE_BUFFER_CALLBACKW)(void);
typedef void (*PEVENT_CALLBACK)(void);
typedef void (*PEVENT_RECORD_CALLBACK)(void);
typedef WORD PROPVAR_PAD1;
typedef WORD PROPVAR_PAD2;
typedef WORD PROPVAR_PAD3;
struct BSTRBLOB { ULONG cbSize; BYTE *pData; };
struct BLOB { ULONG cbSize; BYTE *pBlobData; };
struct CAC { ULONG cElems; CHAR *pElems; };
struct CAUB { ULONG cElems; UCHAR *pElems; };
struct CAI { ULONG cElems; SHORT *pElems; };
struct CAUI { ULONG cElems; USHORT *pElems; };
struct CAL { ULONG cElems; LONG *pElems; };
struct CAUL { ULONG cElems; ULONG *pElems; };
struct CAH { ULONG cElems; struct LARGE_INTEGER *pElems; };
struct CAUH { ULONG cElems; struct ULARGE_INTEGER *pElems; };
struct CAFLT { ULONG cElems; FLOAT *pElems; };
struct CADBL { ULONG cElems; DOUBLE *pElems; };
struct CABOOL { ULONG cElems; VARIANT_BOOL *pElems; };
struct CASCODE { ULONG cElems; SCODE *pElems; };
struct CACY { ULONG cElems; struct CY *pElems; };
struct CADATE { ULONG cElems; DATE *pElems; };
struct CAFILETIME { ULONG cElems; struct FILETIME *pElems; };
struct CACLSID { ULONG cElems; CLSID *pElems; };
struct CACLIPDATA { ULONG cElems; struct CLIPDATA *pElems; };
struct CABSTR { ULONG cElems; BSTR *pElems; };
struct CABSTRBLOB { ULONG cElems; struct BSTRBLOB *pElems; };
struct CALPSTR { ULONG cElems; LPSTR *pElems; };
struct CALPWSTR { ULONG cElems; LPWSTR *pElems; };
struct CAPROPVARIANT { ULONG cElems; struct PROPVARIANT *pElems; };
typedef DISPID MEMBERID;
enum TYPEKIND { TKIND_ENUM, TKIND_RECORD, TKIND_MODULE, TKIND_INTERFACE, TKIND_DISPATCH, TKIND_COCLASS, TKIND_ALIAS, TKIND_UNION, TKIND_MAX };
enum FUNCKIND { FUNC_VIRTUAL, FUNC_PUREVIRTUAL, FUNC_NONVIRTUAL, FUNC_STATIC, FUNC_DISPATCH };
enum __bitmask INVOKEKIND { INVOKE_FUNC = 1, INVOKE_PROPERTYGET, INVOKE_PROPERTYPUT = 4, INVOKE_PROPERTYPUTREF = 8 };
enum CALLCONV { CC_FASTCALL, CC_CDECL, CC_MSCPASCAL, CC_PASCAL = 2, CC_MACPASCAL, CC_STDCALL, CC_FPFASTCALL, CC_SYSCALL, CC_MPWCDECL, CC_MPWPASCAL, CC_MAX };
enum VARKIND { VAR_PERINSTANCE, VAR_STATIC, VAR_CONST, VAR_DISPATCH };
typedef DWORD HREFTYPE;
enum SYSKIND { SYS_WIN16, SYS_WIN32, SYS_MAC, SYS_WIN64 };
typedef void (*GENERIC_BINDING_ROUTINE)(void);
typedef void (*GENERIC_UNBIND_ROUTINE)(void);
struct PROCESSOR_GROUP_INFO { BYTE MaximumProcessorCount; BYTE ActiveProcessorCount; BYTE Reserved[38]; KAFFINITY ActiveProcessorMask; };
typedef int32_t FXPT2DOT30;
typedef ULONG NET_IFINDEX;
struct CTL_USAGE { DWORD cUsageIdentifier; LPSTR *rgpszUsageIdentifier; };
struct XSTATE_FEATURE { DWORD Offset; DWORD Size; };
typedef LONG DISPID;
#ifndef _WIN64
struct FLOATING_SAVE_AREA { DWORD ControlWord; DWORD StatusWord; DWORD TagWord; DWORD ErrorOffset; DWORD ErrorSelector; DWORD DataOffset; DWORD DataSelector; BYTE RegisterArea[80]; DWORD Spare0; };
#endif
