// Types that both windows-sys 0.61 and our library have, with the fields they share.
compare! {
    Wdk::Foundation {
        ACCESS_STATE: OperationID SecurityEvaluated GenerateAudit GenerateOnClose PrivilegesAllocated Flags RemainingDesiredAccess PreviouslyGrantedAccess OriginalDesiredAccess SubjectSecurityContext SecurityDescriptor AuxData Privileges AuditPrivileges ObjectName ObjectTypeName;
        DEVICE_OBJECT: Type Size ReferenceCount DriverObject NextDevice AttachedDevice CurrentIrp Timer Flags Characteristics Vpb DeviceExtension DeviceType StackSize Queue AlignmentRequirement DeviceQueue Dpc ActiveThreadCount SecurityDescriptor DeviceLock SectorSize Spare1 DeviceObjectExtension Reserved;
        DEVOBJ_EXTENSION: Type Size DeviceObject PowerFlags Dope ExtensionFlags DeviceNode AttachedTo StartIoCount StartIoKey StartIoFlags Vpb DependencyNode InterruptContext InterruptCount VerifierContext;
        DISPATCHER_HEADER: SignalState WaitListHead;
        DRIVER_EXTENSION: DriverObject AddDevice Count ServiceKeyName;
        DRIVER_OBJECT: Type Size DeviceObject Flags DriverStart DriverSize DriverSection DriverExtension DriverName HardwareDatabase FastIoDispatch DriverInit DriverStartIo DriverUnload MajorFunction;
        ERESOURCE: SystemResourcesList OwnerTable ActiveCount SharedWaiters ExclusiveWaiters OwnerEntry ActiveEntries ContentionCount NumberOfSharedWaiters NumberOfExclusiveWaiters SpinLock;
        FAST_IO_DISPATCH: SizeOfFastIoDispatch FastIoCheckIfPossible FastIoRead FastIoWrite FastIoQueryBasicInfo FastIoQueryStandardInfo FastIoLock FastIoUnlockSingle FastIoUnlockAll FastIoUnlockAllByKey FastIoDeviceControl AcquireFileForNtCreateSection ReleaseFileForNtCreateSection FastIoDetachDevice FastIoQueryNetworkOpenInfo AcquireForModWrite MdlRead MdlReadComplete PrepareMdlWrite MdlWriteComplete FastIoReadCompressed FastIoWriteCompressed MdlReadCompleteCompressed MdlWriteCompleteCompressed FastIoQueryOpen ReleaseForModWrite AcquireForCcFlush ReleaseForCcFlush;
        FAST_MUTEX: Count Owner Contention Event OldIrql;
        FILE_OBJECT: Type Size DeviceObject Vpb FsContext FsContext2 SectionObjectPointer PrivateCacheMap FinalStatus RelatedFileObject LockOperation DeletePending ReadAccess WriteAccess DeleteAccess SharedRead SharedWrite SharedDelete Flags FileName CurrentByteOffset Waiters Busy LastLock Lock Event CompletionContext IrpListLock IrpList FileObjectExtension;
        IO_SECURITY_CONTEXT: SecurityQos AccessState DesiredAccess FullCreateOptions;
        IO_STACK_LOCATION: MajorFunction MinorFunction Flags Control Parameters DeviceObject FileObject CompletionRoutine Context;
        IRP: Type Size MdlAddress Flags AssociatedIrp ThreadListEntry IoStatus RequestorMode PendingReturned StackCount CurrentLocation Cancel CancelIrql ApcEnvironment AllocationFlags UserEvent Overlay CancelRoutine UserBuffer Tail;
        KDEVICE_QUEUE: Type Size DeviceListHead Lock;
        KDPC: DpcListEntry ProcessorHistory DeferredRoutine DeferredContext SystemArgument1 SystemArgument2 DpcData;
        KEVENT: Header;
        KMUTANT: Header MutantListEntry OwnerThread ApcDisable;
        KWAIT_BLOCK: WaitListEntry WaitType BlockState WaitKey Object SparePtr;
        MDL: Next Size MdlFlags Process MappedSystemVa StartVa ByteCount ByteOffset;
        OBJECT_ATTRIBUTES: Length RootDirectory ObjectName Attributes SecurityDescriptor SecurityQualityOfService;
        OBJECT_NAME_INFORMATION: Name;
        OWNER_ENTRY: OwnerThread;
        RTL_SPLAY_LINKS: Parent LeftChild RightChild;
        SECTION_OBJECT_POINTERS: DataSectionObject SharedCacheMap ImageSectionObject;
        SECURITY_SUBJECT_CONTEXT: ClientToken ImpersonationLevel PrimaryToken ProcessAuditId;
        VPB: Type Size Flags VolumeLabelLength DeviceObject RealDevice SerialNumber ReferenceCount VolumeLabel;
        WORK_QUEUE_ITEM: List WorkerRoutine Parameter;
    }
    Wdk::Storage::FileSystem {
        ACE_HEADER: AceType AceFlags AceSize;
        CACHE_MANAGER_CALLBACKS: AcquireForLazyWrite ReleaseFromLazyWrite AcquireForReadAhead ReleaseFromReadAhead;
        CC_FILE_SIZES: AllocationSize FileSize ValidDataLength;
        FILE_ACCESS_INFORMATION: AccessFlags;
        FILE_ALIGNMENT_INFORMATION: AlignmentRequirement;
        FILE_ALLOCATION_INFORMATION: AllocationSize;
        FILE_ALL_INFORMATION: BasicInformation StandardInformation InternalInformation EaInformation AccessInformation PositionInformation ModeInformation AlignmentInformation NameInformation;
        FILE_BASIC_INFORMATION: CreationTime LastAccessTime LastWriteTime ChangeTime FileAttributes;
        FILE_BOTH_DIR_INFORMATION: NextEntryOffset FileIndex CreationTime LastAccessTime LastWriteTime ChangeTime EndOfFile AllocationSize FileAttributes FileNameLength EaSize ShortNameLength ShortName FileName;
        FILE_COMPLETION_INFORMATION: Port Key;
        FILE_DIRECTORY_INFORMATION: NextEntryOffset FileIndex CreationTime LastAccessTime LastWriteTime ChangeTime EndOfFile AllocationSize FileAttributes FileNameLength FileName;
        FILE_DISPOSITION_INFORMATION: DeleteFile;
        FILE_DISPOSITION_INFORMATION_EX: Flags;
        FILE_EA_INFORMATION: EaSize;
        FILE_FS_ATTRIBUTE_INFORMATION: FileSystemAttributes MaximumComponentNameLength FileSystemNameLength FileSystemName;
        FILE_FULL_DIR_INFORMATION: NextEntryOffset FileIndex CreationTime LastAccessTime LastWriteTime ChangeTime EndOfFile AllocationSize FileAttributes FileNameLength EaSize FileName;
        FILE_FULL_EA_INFORMATION: NextEntryOffset Flags EaNameLength EaValueLength EaName;
        FILE_GET_EA_INFORMATION: NextEntryOffset EaNameLength EaName;
        FILE_ID_BOTH_DIR_INFORMATION: NextEntryOffset FileIndex CreationTime LastAccessTime LastWriteTime ChangeTime EndOfFile AllocationSize FileAttributes FileNameLength EaSize ShortNameLength ShortName FileId FileName;
        FILE_ID_FULL_DIR_INFORMATION: NextEntryOffset FileIndex CreationTime LastAccessTime LastWriteTime ChangeTime EndOfFile AllocationSize FileAttributes FileNameLength EaSize FileId FileName;
        FILE_INTERNAL_INFORMATION: IndexNumber;
        FILE_LINK_INFORMATION: RootDirectory FileNameLength FileName;
        FILE_LOCK: CompleteLockIrpRoutine UnlockRoutine FastIoIsQuestionable SpareC LockInformation LastReturnedLockInfo LastReturnedLock LockRequestsInProgress;
        FILE_LOCK_INFO: StartingByte Length ExclusiveLock Key FileObject ProcessId EndingByte;
        FILE_MODE_INFORMATION: Mode;
        FILE_NAMES_INFORMATION: NextEntryOffset FileIndex FileNameLength FileName;
        FILE_NAME_INFORMATION: FileNameLength FileName;
        FILE_NETWORK_OPEN_INFORMATION: CreationTime LastAccessTime LastWriteTime ChangeTime AllocationSize EndOfFile FileAttributes;
        FILE_PIPE_INFORMATION: ReadMode CompletionMode;
        FILE_PIPE_LOCAL_INFORMATION: NamedPipeType NamedPipeConfiguration MaximumInstances CurrentInstances InboundQuota ReadDataAvailable OutboundQuota WriteQuotaAvailable NamedPipeState NamedPipeEnd;
        FILE_POSITION_INFORMATION: CurrentByteOffset;
        FILE_RENAME_INFORMATION: RootDirectory FileNameLength FileName;
        FILE_STANDARD_INFORMATION: AllocationSize EndOfFile NumberOfLinks DeletePending Directory;
        FILE_STREAM_INFORMATION: NextEntryOffset StreamNameLength StreamSize StreamAllocationSize StreamName;
        FSRTL_ADVANCED_FCB_HEADER: FastMutex FilterContexts PushLock FileContextSupportPointer AePushLock BypassIoOpenCount;
        FSRTL_COMMON_FCB_HEADER: NodeTypeCode NodeByteSize Flags IsFastIoPossible Flags2 Resource PagingIoResource AllocationSize FileSize ValidDataLength;
        KAPC_STATE: ApcListHead Process KernelApcPending;
        OPLOCK_KEY_ECP_CONTEXT: OplockKey Reserved;
        QUERY_PATH_REQUEST: PathNameLength SecurityContext FilePathName;
        QUERY_PATH_RESPONSE: LengthAccepted;
        REPARSE_DATA_BUFFER: ReparseTag ReparseDataLength Reserved;
        RTL_HEAP_MEMORY_LIMIT_DATA: CommitLimitBytes CommitLimitFailureCode MaxAllocationSizeBytes AllocationLimitFailureCode;
        SecBuffer: cbBuffer BufferType pvBuffer;
        SecBufferDesc: ulVersion cBuffers pBuffers;
        SecHandle: dwLower dwUpper;
        TUNNEL: Mutex Cache TimerQueue NumEntries;
    }
    Wdk::System::Registry {
        KEY_VALUE_ENTRY: ValueName DataLength DataOffset Type;
    }
    Wdk::System::SystemServices {
        ARM64_NT_CONTEXT: ContextFlags Cpsr Sp Pc V Fpcr Fpsr Bcr Bvr Wcr Wvr;
        BUS_INTERFACE_STANDARD: Size Version Context InterfaceReference InterfaceDereference TranslateBusAddress GetDmaAdapter SetBusData GetBusData;
        CM_FULL_RESOURCE_DESCRIPTOR: InterfaceType BusNumber PartialResourceList;
        CM_PARTIAL_RESOURCE_DESCRIPTOR: Type ShareDisposition Flags u;
        CM_PARTIAL_RESOURCE_LIST: Version Revision Count PartialDescriptors;
        CM_RESOURCE_LIST: Count List;
        DEVICE_CAPABILITIES: Size Version Address UINumber DeviceState SystemWake DeviceWake D1Latency D2Latency D3Latency;
        DEVICE_DESCRIPTION: Version Master ScatterGather DemandMode AutoInitialize Dma32BitAddresses IgnoreCount Reserved1 Dma64BitAddresses BusNumber DmaChannel InterfaceType DmaWidth DmaSpeed MaximumLength DmaPort DmaAddressWidth DmaControllerInstance DmaRequestLine DeviceAddress;
        DMA_ADAPTER: Version Size DmaOperations;
        DMA_OPERATIONS: Size PutDmaAdapter AllocateCommonBuffer FreeCommonBuffer AllocateAdapterChannel FlushAdapterBuffers FreeAdapterChannel FreeMapRegisters MapTransfer GetDmaAlignment ReadDmaCounter GetScatterGatherList PutScatterGatherList CalculateScatterGatherList BuildScatterGatherList BuildMdlFromScatterGatherList GetDmaAdapterInfo GetDmaTransferInfo InitializeDmaTransferContext AllocateCommonBufferEx AllocateAdapterChannelEx ConfigureAdapterChannel CancelAdapterChannel MapTransferEx GetScatterGatherListEx BuildScatterGatherListEx FlushAdapterBuffersEx FreeAdapterObject CancelMappedTransfer AllocateDomainCommonBuffer FlushDmaBuffer JoinDmaDomain LeaveDmaDomain GetDmaDomain AllocateCommonBufferWithBounds AllocateCommonBufferVector GetCommonBufferFromVectorByIndex FreeCommonBufferFromVector FreeCommonBufferVector CreateCommonBufferFromMdl;
        EX_RUNDOWN_REF: ;
        FILE_END_OF_FILE_INFORMATION: EndOfFile;
        FILE_FS_DEVICE_INFORMATION: DeviceType Characteristics;
        FILE_FS_FULL_SIZE_INFORMATION: TotalAllocationUnits CallerAvailableAllocationUnits ActualAvailableAllocationUnits SectorsPerAllocationUnit BytesPerSector;
        FILE_FS_SIZE_INFORMATION: TotalAllocationUnits AvailableAllocationUnits SectorsPerAllocationUnit BytesPerSector;
        FILE_FS_VOLUME_INFORMATION: VolumeCreationTime VolumeSerialNumber VolumeLabelLength SupportsObjects VolumeLabel;
        IMAGE_INFO: ImageBase ImageSelector ImageSize ImageSectionNumber;
        IMAGE_INFO_EX: Size ImageInfo FileObject;
        INITIAL_PRIVILEGE_SET: PrivilegeCount Control Privilege;
        INTERFACE: Size Version Context InterfaceReference InterfaceDereference;
        IO_REMOVE_LOCK: Common;
        IO_REMOVE_LOCK_COMMON_BLOCK: Removed Reserved IoCount RemoveEvent;
        IO_RESOURCE_DESCRIPTOR: Option Type ShareDisposition Spare1 Flags Spare2 u;
        IO_RESOURCE_LIST: Version Revision Count Descriptors;
        IO_RESOURCE_REQUIREMENTS_LIST: ListSize InterfaceType BusNumber SlotNumber Reserved AlternativeLists List;
        KAPC: Type AllFlags Size SpareByte1 SpareLong0 Thread ApcListEntry Reserved NormalContext SystemArgument1 SystemArgument2 ApcStateIndex ApcMode Inserted;
        KBUGCHECK_CALLBACK_RECORD: Entry CallbackRoutine Buffer Length Component Checksum State;
        KBUGCHECK_REASON_CALLBACK_RECORD: Entry CallbackRoutine Component Checksum Reason State;
        KDEVICE_QUEUE_ENTRY: DeviceListEntry SortKey Inserted;
        KEY_BASIC_INFORMATION: LastWriteTime TitleIndex NameLength Name;
        KEY_CACHED_INFORMATION: LastWriteTime TitleIndex SubKeys MaxNameLen Values MaxValueNameLen MaxValueDataLen NameLength;
        KEY_FULL_INFORMATION: LastWriteTime TitleIndex ClassOffset ClassLength SubKeys MaxNameLen MaxClassLen Values MaxValueNameLen MaxValueDataLen Class;
        KEY_NAME_INFORMATION: NameLength Name;
        KEY_NODE_INFORMATION: LastWriteTime TitleIndex ClassOffset ClassLength NameLength Name;
        KEY_VALUE_BASIC_INFORMATION: TitleIndex Type NameLength Name;
        KEY_VALUE_FULL_INFORMATION: TitleIndex Type DataOffset DataLength NameLength Name;
        KEY_VALUE_PARTIAL_INFORMATION: TitleIndex Type DataLength Data;
        KEY_VALUE_PARTIAL_INFORMATION_ALIGN64: Type DataLength Data;
        KEY_VIRTUALIZATION_INFORMATION: ;
        KFLOATING_SAVE: ;
        KLOCK_QUEUE_HANDLE: LockQueue OldIrql;
        KSEMAPHORE: Header Limit;
        KSPIN_LOCK_QUEUE: Next Lock;
        KSYSTEM_TIME: LowPart High1Time High2Time;
        KTIMER: Header DueTime TimerListEntry Dpc Period;
        KUSER_SHARED_DATA: TickCountLowDeprecated TickCountMultiplier InterruptTime SystemTime TimeZoneBias ImageNumberLow ImageNumberHigh NtSystemRoot MaxStackTraceDepth CryptoExponent TimeZoneId LargePageMinimum AitSamplingValue AppCompatFlag RNGSeedVersion GlobalValidationRunlevel TimeZoneBiasStamp NtBuildNumber NtProductType ProductTypeIsValid Reserved0 NativeProcessorArchitecture NtMajorVersion NtMinorVersion ProcessorFeatures Reserved1 Reserved3 TimeSlip AlternativeArchitecture BootId SystemExpirationDate SuiteMask KdDebuggerEnabled CyclesPerYield ActiveConsoleId DismountCount ComPlusPackage LastSystemRITEventTickCount NumberOfPhysicalPages SafeBootMode Reserved12 DataFlagsPad TestRetInstruction QpcFrequency SystemCall Reserved2 SystemCallPad Cookie CookiePad ConsoleSessionForegroundProcessId TimeUpdateLock BaselineSystemTimeQpc BaselineInterruptTimeQpc QpcSystemTimeIncrement QpcInterruptTimeIncrement QpcSystemTimeIncrementShift QpcInterruptTimeIncrementShift UnparkedProcessorCount EnclaveFeatureMask TelemetryCoverageRound UserModeGlobalLogger ImageFileExecutionOptions LangGenerationCount Reserved4 InterruptTimeBias QpcBias ActiveProcessorCount ActiveGroupCount Reserved9 TimeZoneBiasEffectiveStart TimeZoneBiasEffectiveEnd XState FeatureConfigurationChangeStamp Spare UserPointerAuthMask;
        MCG_STATUS: QuadPart;
        NT_TIB32: ExceptionList StackBase StackLimit SubSystemTib ArbitraryUserPointer;
        OB_CALLBACK_REGISTRATION: Version OperationRegistrationCount Altitude RegistrationContext OperationRegistration;
        OB_OPERATION_REGISTRATION: ObjectType Operations PreOperation PostOperation;
        OB_POST_OPERATION_INFORMATION: Operation Object ObjectType CallContext ReturnStatus Parameters;
        OB_PRE_OPERATION_INFORMATION: Operation Object ObjectType CallContext Parameters;
        PCI_CAPABILITIES_HEADER: CapabilityID Next;
        PCI_COMMON_CONFIG: DeviceSpecific;
        PCI_COMMON_HEADER: VendorID DeviceID Command Status RevisionID ProgIf SubClass BaseClass CacheLineSize LatencyTimer HeaderType BIST u;
        PCI_EXPRESS_CAPABILITIES_REGISTER: AsUSHORT;
        PCI_EXPRESS_CAPABILITY: Header ExpressCapabilities DeviceCapabilities DeviceControl DeviceStatus LinkCapabilities LinkControl LinkStatus SlotCapabilities SlotControl SlotStatus RootControl RootCapabilities RootStatus DeviceCapabilities2 DeviceControl2 DeviceStatus2 LinkCapabilities2 LinkControl2 LinkStatus2;
        PCI_EXPRESS_DEVICE_CAPABILITIES_2_REGISTER: AsULONG;
        PCI_EXPRESS_DEVICE_CAPABILITIES_REGISTER: AsULONG;
        PCI_EXPRESS_DEVICE_CONTROL_2_REGISTER: AsUSHORT;
        PCI_EXPRESS_DEVICE_CONTROL_REGISTER: AsUSHORT;
        PCI_EXPRESS_DEVICE_STATUS_2_REGISTER: AsUSHORT;
        PCI_EXPRESS_DEVICE_STATUS_REGISTER: AsUSHORT;
        PCI_EXPRESS_LINK_CAPABILITIES_2_REGISTER: AsULONG;
        PCI_EXPRESS_LINK_CAPABILITIES_REGISTER: AsULONG;
        PCI_EXPRESS_LINK_CONTROL_2_REGISTER: AsUSHORT;
        PCI_EXPRESS_LINK_CONTROL_REGISTER: AsUSHORT;
        PCI_EXPRESS_LINK_STATUS_2_REGISTER: AsUSHORT;
        PCI_EXPRESS_LINK_STATUS_REGISTER: AsUSHORT;
        PCI_EXPRESS_ROOT_CAPABILITIES_REGISTER: AsUSHORT;
        PCI_EXPRESS_ROOT_CONTROL_REGISTER: AsUSHORT;
        PCI_EXPRESS_ROOT_STATUS_REGISTER: AsULONG;
        PCI_EXPRESS_SLOT_CAPABILITIES_REGISTER: AsULONG;
        PCI_EXPRESS_SLOT_CONTROL_REGISTER: AsUSHORT;
        PCI_EXPRESS_SLOT_STATUS_REGISTER: AsUSHORT;
        PHYSICAL_MEMORY_RANGE: BaseAddress NumberOfBytes;
        PNP_BUS_INFORMATION: BusTypeGuid LegacyBusType BusNumber;
        POWER_SEQUENCE: SequenceD1 SequenceD2 SequenceD3;
        POWER_STATE: SystemState DeviceState;
        PS_CREATE_NOTIFY_INFO: Size ParentProcessId CreatingThreadId FileObject ImageFileName CommandLine CreationStatus;
        REG_CREATE_KEY_INFORMATION: CompleteName RootObject ObjectType CreateOptions Class SecurityDescriptor SecurityQualityOfService DesiredAccess GrantedAccess Disposition ResultObject CallContext RootObjectContext Transaction Reserved;
        REG_DELETE_KEY_INFORMATION: Object CallContext ObjectContext Reserved;
        REG_POST_OPERATION_INFORMATION: Object Status PreInformation ReturnStatus CallContext ObjectContext Reserved;
        REG_SET_VALUE_KEY_INFORMATION: Object ValueName TitleIndex Type Data DataSize CallContext ObjectContext Reserved;
        RTL_BITMAP: SizeOfBitMap Buffer;
        RTL_QUERY_REGISTRY_TABLE: QueryRoutine Flags Name EntryContext DefaultType DefaultData DefaultLength;
        SCATTER_GATHER_ELEMENT: Address Length Reserved;
        SCATTER_GATHER_LIST: NumberOfElements Reserved Elements;
        SYSTEM_POWER_STATE_CONTEXT: ;
        TIME_FIELDS: Year Month Day Hour Minute Second Milliseconds Weekday;
        WAIT_CONTEXT_BLOCK: DeviceRoutine DeviceContext NumberOfMapRegisters DeviceObject CurrentIrp BufferChainingDpc;
        XSAVE_FORMAT: ControlWord StatusWord TagWord Reserved1 ErrorOpcode ErrorOffset ErrorSelector Reserved2 DataOffset DataSelector Reserved3 MxCsr MxCsr_Mask FloatRegisters XmmRegisters Reserved4;
        XSTATE_CONTEXT: Mask Length Area Buffer;
        XSTATE_SAVE: ;
    }
    Win32::Devices::Communication {
        COMMTIMEOUTS: ReadIntervalTimeout ReadTotalTimeoutMultiplier ReadTotalTimeoutConstant WriteTotalTimeoutMultiplier WriteTotalTimeoutConstant;
        COMSTAT: cbInQue cbOutQue;
        DCB: DCBlength BaudRate wReserved XonLim XoffLim ByteSize Parity StopBits XonChar XoffChar ErrorChar EofChar EvtChar wReserved1;
    }
    Win32::Foundation {
        DECIMAL: wReserved Hi32;
        FILETIME: dwLowDateTime dwHighDateTime;
        LUID: LowPart HighPart;
        POINT: x y;
        POINTL: x y;
        POINTS: x y;
        PROPERTYKEY: fmtid pid;
        RECT: left top right bottom;
        RECTL: left top right bottom;
        SIZE: cx cy;
        SYSTEMTIME: wYear wMonth wDayOfWeek wDay wHour wMinute wSecond wMilliseconds;
        UNICODE_STRING: Length MaximumLength Buffer;
    }
    Win32::Globalization {
        CPINFO: MaxCharSize DefaultChar LeadByte;
        CPINFOEXW: MaxCharSize DefaultChar LeadByte UnicodeDefaultChar CodePage CodePageName;
        NLSVERSIONINFOEX: dwNLSVersionInfoSize dwNLSVersion dwDefinedVersion dwEffectiveId guidCustomVersion;
    }
    Win32::Graphics::Gdi {
        BITMAP: bmType bmWidth bmHeight bmWidthBytes bmPlanes bmBitsPixel bmBits;
        BITMAPCOREHEADER: bcSize bcWidth bcHeight bcPlanes bcBitCount;
        BITMAPFILEHEADER: bfType bfSize bfReserved1 bfReserved2 bfOffBits;
        BITMAPINFO: bmiHeader bmiColors;
        BITMAPINFOHEADER: biSize biWidth biHeight biPlanes biBitCount biCompression biSizeImage biXPelsPerMeter biYPelsPerMeter biClrUsed biClrImportant;
        BITMAPV4HEADER: bV4Size bV4Width bV4Height bV4Planes bV4BitCount bV4V4Compression bV4SizeImage bV4XPelsPerMeter bV4YPelsPerMeter bV4ClrUsed bV4ClrImportant bV4RedMask bV4GreenMask bV4BlueMask bV4AlphaMask bV4CSType bV4Endpoints bV4GammaRed bV4GammaGreen bV4GammaBlue;
        BITMAPV5HEADER: bV5Size bV5Width bV5Height bV5Planes bV5BitCount bV5Compression bV5SizeImage bV5XPelsPerMeter bV5YPelsPerMeter bV5ClrUsed bV5ClrImportant bV5RedMask bV5GreenMask bV5BlueMask bV5AlphaMask bV5CSType bV5Endpoints bV5GammaRed bV5GammaGreen bV5GammaBlue bV5Intent bV5ProfileData bV5ProfileSize bV5Reserved;
        BLENDFUNCTION: BlendOp BlendFlags SourceConstantAlpha AlphaFormat;
        CIEXYZ: ciexyzX ciexyzY ciexyzZ;
        CIEXYZTRIPLE: ciexyzRed ciexyzGreen ciexyzBlue;
        DEVMODEW: dmDeviceName dmSpecVersion dmDriverVersion dmSize dmDriverExtra dmFields dmColor dmDuplex dmYResolution dmTTOption dmCollate dmFormName dmLogPixels dmBitsPerPel dmPelsWidth dmPelsHeight dmDisplayFrequency dmICMMethod dmICMIntent dmMediaType dmDitherType dmReserved1 dmReserved2 dmPanningWidth dmPanningHeight;
        DIBSECTION: dsBm dsBmih dsBitfields dshSection dsOffset;
        DISPLAY_DEVICEW: cb DeviceName DeviceString StateFlags DeviceID DeviceKey;
        ENHMETAHEADER: iType nSize rclBounds rclFrame dSignature nVersion nBytes nRecords nHandles sReserved nDescription offDescription nPalEntries szlDevice szlMillimeters cbPixelFormat offPixelFormat bOpenGL szlMicrometers;
        GLYPHMETRICS: gmBlackBoxX gmBlackBoxY gmptGlyphOrigin gmCellIncX gmCellIncY;
        KERNINGPAIR: wFirst wSecond iKernAmount;
        LOGBRUSH: lbStyle lbColor lbHatch;
        LOGFONTA: lfHeight lfWidth lfEscapement lfOrientation lfWeight lfItalic lfUnderline lfStrikeOut lfCharSet lfOutPrecision lfClipPrecision lfQuality lfPitchAndFamily lfFaceName;
        LOGFONTW: lfHeight lfWidth lfEscapement lfOrientation lfWeight lfItalic lfUnderline lfStrikeOut lfCharSet lfOutPrecision lfClipPrecision lfQuality lfPitchAndFamily lfFaceName;
        LOGPALETTE: palVersion palNumEntries palPalEntry;
        LOGPEN: lopnStyle lopnWidth lopnColor;
        METAHEADER: mtType mtHeaderSize mtVersion mtSize mtNoObjects mtMaxRecord mtNoParameters;
        MONITORINFO: cbSize rcMonitor rcWork dwFlags;
        MONITORINFOEXW: szDevice;
        PAINTSTRUCT: hdc fErase rcPaint fRestore fIncUpdate rgbReserved;
        PALETTEENTRY: peRed peGreen peBlue peFlags;
        RGBQUAD: rgbBlue rgbGreen rgbRed rgbReserved;
        RGBTRIPLE: rgbtBlue rgbtGreen rgbtRed;
        TEXTMETRICA: tmHeight tmAscent tmDescent tmInternalLeading tmExternalLeading tmAveCharWidth tmMaxCharWidth tmWeight tmOverhang tmDigitizedAspectX tmDigitizedAspectY tmFirstChar tmLastChar tmDefaultChar tmBreakChar tmItalic tmUnderlined tmStruckOut tmPitchAndFamily tmCharSet;
        TEXTMETRICW: tmHeight tmAscent tmDescent tmInternalLeading tmExternalLeading tmAveCharWidth tmMaxCharWidth tmWeight tmOverhang tmDigitizedAspectX tmDigitizedAspectY tmFirstChar tmLastChar tmDefaultChar tmBreakChar tmItalic tmUnderlined tmStruckOut tmPitchAndFamily tmCharSet;
    }
    Win32::Graphics::OpenGL {
        PIXELFORMATDESCRIPTOR: nSize nVersion dwFlags iPixelType cColorBits cRedBits cRedShift cGreenBits cGreenShift cBlueBits cBlueShift cAlphaBits cAlphaShift cAccumBits cAccumRedBits cAccumGreenBits cAccumBlueBits cAccumAlphaBits cDepthBits cStencilBits cAuxBuffers iLayerType bReserved dwLayerMask dwVisibleMask dwDamageMask;
    }
    Win32::NetworkManagement::IpHelper {
        FIXED_INFO_W2KSP1: HostName DomainName CurrentDnsServer DnsServerList NodeType ScopeId EnableRouting EnableProxy EnableDns;
        IP_ADAPTER_ADDRESSES_LH: Next AdapterName FirstUnicastAddress FirstAnycastAddress FirstMulticastAddress FirstDnsServerAddress DnsSuffix Description FriendlyName PhysicalAddress PhysicalAddressLength Mtu IfType OperStatus Ipv6IfIndex ZoneIndices FirstPrefix TransmitLinkSpeed ReceiveLinkSpeed FirstWinsServerAddress FirstGatewayAddress Ipv4Metric Ipv6Metric Luid Dhcpv4Server CompartmentId NetworkGuid ConnectionType TunnelType Dhcpv6Server Dhcpv6ClientDuid Dhcpv6ClientDuidLength Dhcpv6Iaid FirstDnsSuffix;
        IP_ADAPTER_INFO: Next ComboIndex AdapterName Description AddressLength Address Index Type DhcpEnabled CurrentIpAddress IpAddressList GatewayList DhcpServer HaveWins PrimaryWinsServer SecondaryWinsServer LeaseObtained LeaseExpires;
        IP_ADAPTER_UNICAST_ADDRESS_LH: Next Address PrefixOrigin SuffixOrigin DadState ValidLifetime PreferredLifetime LeaseLifetime OnLinkPrefixLength;
        IP_ADDRESS_STRING: String;
        IP_ADDR_STRING: Next IpAddress IpMask Context;
        MIB_IFROW: wszName dwIndex dwType dwMtu dwSpeed dwPhysAddrLen bPhysAddr dwAdminStatus dwOperStatus dwLastChange dwInOctets dwInUcastPkts dwInNUcastPkts dwInDiscards dwInErrors dwInUnknownProtos dwOutOctets dwOutUcastPkts dwOutNUcastPkts dwOutDiscards dwOutErrors dwOutQLen dwDescrLen bDescr;
        MIB_IPADDRROW_XP: dwAddr dwIndex dwMask dwBCastAddr dwReasmSize unused1 wType;
        MIB_IPFORWARDROW: dwForwardDest dwForwardMask dwForwardPolicy dwForwardNextHop dwForwardIfIndex dwForwardAge dwForwardNextHopAS dwForwardMetric1 dwForwardMetric2 dwForwardMetric3 dwForwardMetric4 dwForwardMetric5;
        MIB_TCP6ROW_OWNER_PID: ucLocalAddr dwLocalScopeId dwLocalPort ucRemoteAddr dwRemoteScopeId dwRemotePort dwState dwOwningPid;
        MIB_TCPROW_LH: dwLocalAddr dwLocalPort dwRemoteAddr dwRemotePort;
        MIB_TCPROW_OWNER_MODULE: dwState dwLocalAddr dwLocalPort dwRemoteAddr dwRemotePort dwOwningPid liCreateTimestamp OwningModuleInfo;
        MIB_TCPROW_OWNER_PID: dwState dwLocalAddr dwLocalPort dwRemoteAddr dwRemotePort dwOwningPid;
        MIB_TCPTABLE_OWNER_PID: dwNumEntries table;
        MIB_UDPROW_OWNER_PID: dwLocalAddr dwLocalPort dwOwningPid;
    }
    Win32::NetworkManagement::Ndis {
        NET_LUID_LH: Value Info;
    }
    Win32::Networking::WinSock {
        ADDRINFOEXW: ai_flags ai_family ai_socktype ai_protocol ai_addrlen ai_canonname ai_addr ai_blob ai_bloblen ai_provider ai_next;
        ADDRINFOW: ai_flags ai_family ai_socktype ai_protocol ai_addrlen ai_canonname ai_addr ai_next;
        ARP_HEADER: HardwareAddressSpace ProtocolAddressSpace HardwareAddressLength ProtocolAddressLength Opcode;
        ETHERNET_HEADER: Destination Source;
        FD_SET: fd_count fd_array;
        HOSTENT: h_name h_aliases h_addrtype h_length h_addr_list;
        ICMP_HEADER: Type Code Checksum;
        IN6_ADDR: u;
        IN_ADDR: S_un;
        IPV4_HEADER: TotalLength Identification TimeToLive Protocol HeaderChecksum SourceAddress DestinationAddress;
        IPV6_HEADER: PayloadLength NextHeader HopLimit SourceAddress DestinationAddress;
        IP_MREQ: imr_multiaddr imr_interface;
        LINGER: l_onoff l_linger;
        PROTOENT: p_name p_aliases p_proto;
        SCOPE_ID: ;
        SERVENT: s_name s_aliases s_proto s_port;
        SOCKADDR: sa_family sa_data;
        SOCKADDR_IN: sin_family sin_port sin_addr sin_zero;
        SOCKADDR_IN6: sin6_family sin6_port sin6_flowinfo sin6_addr;
        SOCKADDR_INET: Ipv4 Ipv6 si_family;
        SOCKADDR_STORAGE: ss_family __ss_pad1 __ss_align __ss_pad2;
        SOCKET_ADDRESS: lpSockaddr iSockaddrLength;
        TIMEVAL: tv_sec tv_usec;
        TRANSMIT_FILE_BUFFERS: Head HeadLength Tail TailLength;
        VLAN_TAG: Type;
        WSABUF: len buf;
        WSADATA: wVersion wHighVersion iMaxSockets iMaxUdpDg lpVendorInfo szDescription szSystemStatus;
        WSAMSG: name namelen lpBuffers dwBufferCount Control dwFlags;
        WSANETWORKEVENTS: lNetworkEvents iErrorCode;
        WSAPROTOCOLCHAIN: ChainLen ChainEntries;
        WSAPROTOCOL_INFOA: dwServiceFlags1 dwServiceFlags2 dwServiceFlags3 dwServiceFlags4 dwProviderFlags ProviderId dwCatalogEntryId ProtocolChain iVersion iAddressFamily iMaxSockAddr iMinSockAddr iSocketType iProtocol iProtocolMaxOffset iNetworkByteOrder iSecurityScheme dwMessageSize dwProviderReserved szProtocol;
        WSAPROTOCOL_INFOW: dwServiceFlags1 dwServiceFlags2 dwServiceFlags3 dwServiceFlags4 dwProviderFlags ProviderId dwCatalogEntryId ProtocolChain iVersion iAddressFamily iMaxSockAddr iMinSockAddr iSocketType iProtocol iProtocolMaxOffset iNetworkByteOrder iSecurityScheme dwMessageSize dwProviderReserved szProtocol;
    }
    Win32::Security {
        ACCESS_ALLOWED_ACE: Header Mask SidStart;
        ACCESS_ALLOWED_CALLBACK_ACE: Header Mask SidStart;
        ACCESS_ALLOWED_OBJECT_ACE: Header Mask Flags ObjectType InheritedObjectType SidStart;
        ACCESS_DENIED_ACE: Header Mask SidStart;
        ACCESS_DENIED_OBJECT_ACE: Header Mask Flags ObjectType InheritedObjectType SidStart;
        ACE_HEADER: AceType AceFlags AceSize;
        ACL: AclRevision Sbz1 AclSize AceCount Sbz2;
        CLAIM_SECURITY_ATTRIBUTES_INFORMATION: Version Reserved AttributeCount Attribute;
        CLAIM_SECURITY_ATTRIBUTE_V1: Name ValueType Reserved Flags ValueCount Values;
        GENERIC_MAPPING: GenericRead GenericWrite GenericExecute GenericAll;
        LUID_AND_ATTRIBUTES: Luid Attributes;
        OBJECT_TYPE_LIST: Level Sbz ObjectType;
        PRIVILEGE_SET: PrivilegeCount Control Privilege;
        QUOTA_LIMITS: PagedPoolLimit NonPagedPoolLimit MinimumWorkingSetSize MaximumWorkingSetSize PagefileLimit TimeLimit;
        SECURITY_ATTRIBUTES: nLength lpSecurityDescriptor bInheritHandle;
        SECURITY_CAPABILITIES: AppContainerSid Capabilities CapabilityCount Reserved;
        SECURITY_DESCRIPTOR: Revision Sbz1 Control Owner Group Sacl Dacl;
        SECURITY_DESCRIPTOR_RELATIVE: Revision Sbz1 Control Owner Group Sacl Dacl;
        SECURITY_QUALITY_OF_SERVICE: Length ImpersonationLevel ContextTrackingMode EffectiveOnly;
        SID: Revision SubAuthorityCount IdentifierAuthority SubAuthority;
        SID_AND_ATTRIBUTES: Sid Attributes;
        SID_IDENTIFIER_AUTHORITY: Value;
        SYSTEM_AUDIT_ACE: Header Mask SidStart;
        SYSTEM_AUDIT_OBJECT_ACE: Header Mask Flags ObjectType InheritedObjectType SidStart;
        SYSTEM_MANDATORY_LABEL_ACE: Header Mask SidStart;
        TOKEN_ACCESS_INFORMATION: SidHash RestrictedSidHash Privileges AuthenticationId TokenType ImpersonationLevel MandatoryPolicy Flags AppContainerNumber PackageSid CapabilitiesHash TrustLevelSid SecurityAttributes;
        TOKEN_APPCONTAINER_INFORMATION: TokenAppContainer;
        TOKEN_CONTROL: TokenId AuthenticationId ModifiedId TokenSource;
        TOKEN_DEFAULT_DACL: DefaultDacl;
        TOKEN_ELEVATION: TokenIsElevated;
        TOKEN_GROUPS: GroupCount Groups;
        TOKEN_LINKED_TOKEN: LinkedToken;
        TOKEN_MANDATORY_LABEL: Label;
        TOKEN_MANDATORY_POLICY: Policy;
        TOKEN_ORIGIN: OriginatingLogonSession;
        TOKEN_OWNER: Owner;
        TOKEN_PRIMARY_GROUP: PrimaryGroup;
        TOKEN_PRIVILEGES: PrivilegeCount Privileges;
        TOKEN_SOURCE: SourceName SourceIdentifier;
        TOKEN_STATISTICS: TokenId AuthenticationId ExpirationTime TokenType ImpersonationLevel DynamicCharged DynamicAvailable GroupCount PrivilegeCount ModifiedId;
        TOKEN_USER: User;
    }
    Win32::Security::Authentication::Identity {
        SecBuffer: cbBuffer BufferType pvBuffer;
        SecBufferDesc: ulVersion cBuffers pBuffers;
        SecPkgInfoW: fCapabilities wVersion wRPCID cbMaxToken Name Comment;
    }
    Win32::Security::Authorization {
        EXPLICIT_ACCESS_W: grfAccessPermissions grfAccessMode grfInheritance Trustee;
        TRUSTEE_W: pMultipleTrustee MultipleTrusteeOperation TrusteeForm TrusteeType ptstrName;
    }
    Win32::Security::Credentials {
        CREDENTIALW: Flags Type TargetName Comment LastWritten CredentialBlobSize CredentialBlob Persist AttributeCount Attributes TargetAlias UserName;
        CREDENTIAL_ATTRIBUTEW: Keyword Flags ValueSize Value;
        SecHandle: dwLower dwUpper;
    }
    Win32::Security::Cryptography {
        BCRYPT_ALGORITHM_IDENTIFIER: pszName dwClass dwFlags;
        BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO: cbSize dwInfoVersion pbNonce cbNonce pbAuthData cbAuthData pbTag cbTag pbMacContext cbMacContext cbAAD cbData dwFlags;
        BCRYPT_DH_KEY_BLOB: dwMagic cbKey;
        BCRYPT_DSA_KEY_BLOB: dwMagic cbKey Count Seed q;
        BCRYPT_DSA_KEY_BLOB_V2: dwMagic cbKey hashAlgorithm standardVersion cbSeedLength cbGroupSize Count;
        BCRYPT_ECCKEY_BLOB: dwMagic cbKey;
        BCRYPT_KEY_BLOB: Magic;
        BCRYPT_KEY_DATA_BLOB_HEADER: dwMagic dwVersion cbKeyData;
        BCRYPT_KEY_LENGTHS_STRUCT: dwMinLength dwMaxLength dwIncrement;
        BCRYPT_OAEP_PADDING_INFO: pszAlgId pbLabel cbLabel;
        BCRYPT_PKCS1_PADDING_INFO: pszAlgId;
        BCRYPT_PSS_PADDING_INFO: pszAlgId cbSalt;
        BCRYPT_RSAKEY_BLOB: Magic BitLength cbPublicExp cbModulus cbPrime1 cbPrime2;
        BCryptBuffer: cbBuffer BufferType pvBuffer;
        BCryptBufferDesc: ulVersion cBuffers pBuffers;
        CERT_CHAIN_PARA: cbSize RequestedUsage;
        CERT_CONTEXT: dwCertEncodingType pbCertEncoded cbCertEncoded pCertInfo hCertStore;
        CERT_EXTENSION: pszObjId fCritical Value;
        CERT_INFO: dwVersion SerialNumber SignatureAlgorithm Issuer NotBefore NotAfter Subject SubjectPublicKeyInfo IssuerUniqueId SubjectUniqueId cExtension rgExtension;
        CERT_NAME_INFO: cRDN rgRDN;
        CERT_PUBLIC_KEY_INFO: Algorithm PublicKey;
        CERT_USAGE_MATCH: dwType Usage;
        CMSG_SIGNER_INFO: dwVersion Issuer SerialNumber HashAlgorithm HashEncryptionAlgorithm EncryptedHash AuthAttrs UnauthAttrs;
        CRL_CONTEXT: dwCertEncodingType pbCrlEncoded cbCrlEncoded pCrlInfo hCertStore;
        CRYPTPROTECT_PROMPTSTRUCT: cbSize dwPromptFlags hwndApp szPrompt;
        CRYPT_ALGORITHM_IDENTIFIER: pszObjId Parameters;
        CRYPT_ATTRIBUTE: pszObjId cValue rgValue;
        CRYPT_ATTRIBUTES: cAttr rgAttr;
        CRYPT_ATTRIBUTE_TYPE_VALUE: pszObjId Value;
        CRYPT_BIT_BLOB: cbData pbData cUnusedBits;
        CRYPT_INTEGER_BLOB: cbData pbData;
        CRYPT_KEY_PROV_INFO: pwszContainerName pwszProvName dwProvType dwFlags cProvParam rgProvParam dwKeySpec;
        CTL_USAGE: cUsageIdentifier rgpszUsageIdentifier;
        DSSSEED: counter seed;
        HMAC_INFO: HashAlgid pbInnerString cbInnerString pbOuterString cbOuterString;
        PROV_ENUMALGS: aiAlgid dwBitLen dwNameLen szName;
        PROV_ENUMALGS_EX: aiAlgid dwDefaultLen dwMinLen dwMaxLen dwProtocols dwNameLen szName dwLongNameLen szLongName;
        RSAPUBKEY: magic bitlen pubexp;
    }
    Win32::Security::WinTrust {
        SPC_INDIRECT_DATA_CONTENT: Data DigestAlgorithm Digest;
        WINTRUST_DATA: cbStruct pPolicyCallbackData pSIPClientData dwUIChoice fdwRevocationChecks dwUnionChoice dwStateAction hWVTStateData pwszURLReference dwProvFlags dwUIContext pSignatureSettings;
        WIN_CERTIFICATE: dwLength wRevision wCertificateType bCertificate;
    }
    Win32::Storage::FileSystem {
        BY_HANDLE_FILE_INFORMATION: dwFileAttributes ftCreationTime ftLastAccessTime ftLastWriteTime dwVolumeSerialNumber nFileSizeHigh nFileSizeLow nNumberOfLinks nFileIndexHigh nFileIndexLow;
        FILE_BASIC_INFO: CreationTime LastAccessTime LastWriteTime ChangeTime FileAttributes;
        FILE_DISPOSITION_INFO: ;
        FILE_ID_128: Identifier;
        FILE_ID_BOTH_DIR_INFO: NextEntryOffset FileIndex CreationTime LastAccessTime LastWriteTime ChangeTime EndOfFile AllocationSize FileAttributes FileNameLength EaSize ShortNameLength ShortName FileId FileName;
        FILE_ID_INFO: VolumeSerialNumber FileId;
        FILE_NAME_INFO: FileNameLength FileName;
        FILE_NOTIFY_INFORMATION: NextEntryOffset Action FileNameLength FileName;
        FILE_RENAME_INFO: RootDirectory FileNameLength FileName;
        FILE_STANDARD_INFO: AllocationSize EndOfFile NumberOfLinks DeletePending Directory;
        FILE_STREAM_INFO: NextEntryOffset StreamNameLength StreamSize StreamAllocationSize StreamName;
        OFSTRUCT: cBytes fFixedDisk nErrCode Reserved1 Reserved2 szPathName;
        REPARSE_GUID_DATA_BUFFER: ReparseTag ReparseDataLength Reserved ReparseGuid GenericReparseBuffer;
        VS_FIXEDFILEINFO: dwSignature dwStrucVersion dwFileVersionMS dwFileVersionLS dwProductVersionMS dwProductVersionLS dwFileFlagsMask dwFileFlags dwFileOS dwFileType dwFileSubtype dwFileDateMS dwFileDateLS;
        WIN32_FILE_ATTRIBUTE_DATA: dwFileAttributes ftCreationTime ftLastAccessTime ftLastWriteTime nFileSizeHigh nFileSizeLow;
        WIN32_FIND_DATAA: dwFileAttributes ftCreationTime ftLastAccessTime ftLastWriteTime nFileSizeHigh nFileSizeLow dwReserved0 dwReserved1 cFileName cAlternateFileName;
        WIN32_FIND_DATAW: dwFileAttributes ftCreationTime ftLastAccessTime ftLastWriteTime nFileSizeHigh nFileSizeLow dwReserved0 dwReserved1 cFileName cAlternateFileName;
        WIN32_FIND_STREAM_DATA: StreamSize cStreamName;
        WIN32_STREAM_ID: dwStreamId dwStreamAttributes Size dwStreamNameSize cStreamName;
    }
    Win32::System::ApplicationInstallationAndServicing {
        ACTCTXW: cbSize dwFlags lpSource wProcessorArchitecture wLangId lpAssemblyDirectory lpResourceName lpApplicationName hModule;
        ACTCTX_SECTION_KEYED_DATA: cbSize ulDataFormatVersion lpData ulLength lpSectionGlobalData ulSectionGlobalDataLength lpSectionBase ulSectionTotalLength hActCtx ulAssemblyRosterIndex ulFlags AssemblyMetadata;
    }
    Win32::System::Com {
        BIND_OPTS: cbStruct grfFlags grfMode dwTickCountDeadline;
        BLOB: cbSize pBlobData;
        COAUTHINFO: dwAuthnSvc dwAuthzSvc pwszServerPrincName dwAuthnLevel dwImpersonationLevel pAuthIdentityData dwCapabilities;
        COSERVERINFO: dwReserved1 pwszName pAuthInfo dwReserved2;
        CY: int64;
        DISPPARAMS: rgvarg rgdispidNamedArgs cArgs cNamedArgs;
        DVTARGETDEVICE: tdSize tdDriverNameOffset tdDeviceNameOffset tdPortNameOffset tdExtDevmodeOffset tdData;
        ELEMDESC: tdesc;
        EXCEPINFO: wCode wReserved bstrSource bstrDescription bstrHelpFile dwHelpContext pvReserved pfnDeferredFillIn scode;
        FORMATETC: cfFormat ptd dwAspect lindex tymed;
        FUNCDESC: memid lprgscode lprgelemdescParam funckind invkind callconv cParams cParamsOpt oVft cScodes elemdescFunc wFuncFlags;
        IDLDESC: dwReserved wIDLFlags;
        INTERFACEINFO: pUnk iid wMethod;
        MULTI_QI: pIID pItf hr;
        SAFEARRAY: cDims fFeatures cbElements cLocks pvData rgsabound;
        SAFEARRAYBOUND: cElements lLbound;
        STATSTG: pwcsName cbSize mtime ctime atime grfMode grfLocksSupported clsid grfStateBits reserved;
        TLIBATTR: guid lcid syskind wMajorVerNum wMinorVerNum wLibFlags;
        TYPEATTR: guid lcid dwReserved memidConstructor memidDestructor lpstrSchema cbSizeInstance typekind cFuncs cVars cImplTypes cbSizeVft cbAlignment wTypeFlags wMajorVerNum wMinorVerNum tdescAlias idldescType;
        TYPEDESC: vt;
        VARDESC: memid lpstrSchema elemdescVar wVarFlags varkind;
    }
    Win32::System::Com::StructuredStorage {
        BSTRBLOB: cbSize pData;
        CABOOL: cElems pElems;
        CABSTR: cElems pElems;
        CABSTRBLOB: cElems pElems;
        CAC: cElems pElems;
        CACLIPDATA: cElems pElems;
        CACLSID: cElems pElems;
        CACY: cElems pElems;
        CADATE: cElems pElems;
        CADBL: cElems pElems;
        CAFILETIME: cElems pElems;
        CAFLT: cElems pElems;
        CAH: cElems pElems;
        CAI: cElems pElems;
        CAL: cElems pElems;
        CALPSTR: cElems pElems;
        CALPWSTR: cElems pElems;
        CAPROPVARIANT: cElems pElems;
        CASCODE: cElems pElems;
        CAUB: cElems pElems;
        CAUH: cElems pElems;
        CAUI: cElems pElems;
        CAUL: cElems pElems;
        CLIPDATA: cbSize ulClipFmt pClipData;
        PROPVARIANT: ;
    }
    Win32::System::Console {
        CHAR_INFO: Char Attributes;
        CONSOLE_CURSOR_INFO: dwSize bVisible;
        CONSOLE_SCREEN_BUFFER_INFO: dwSize dwCursorPosition wAttributes srWindow dwMaximumWindowSize;
        COORD: X Y;
        FOCUS_EVENT_RECORD: bSetFocus;
        INPUT_RECORD: EventType Event;
        KEY_EVENT_RECORD: bKeyDown wRepeatCount wVirtualKeyCode wVirtualScanCode uChar dwControlKeyState;
        MENU_EVENT_RECORD: dwCommandId;
        MOUSE_EVENT_RECORD: dwMousePosition dwButtonState dwControlKeyState dwEventFlags;
        SMALL_RECT: Left Top Right Bottom;
        WINDOW_BUFFER_SIZE_RECORD: dwSize;
    }
    Win32::System::DataExchange {
        COPYDATASTRUCT: dwData cbData lpData;
        METAFILEPICT: mm xExt yExt hMF;
    }
    Win32::System::Diagnostics::Debug {
        ADDRESS64: Offset Segment Mode;
        API_VERSION: MajorVersion MinorVersion Revision Reserved;
        ARM64_NT_CONTEXT: ContextFlags Cpsr Sp Pc V Fpcr Fpsr Bcr Bvr Wcr Wvr;
        ARM64_NT_NEON128: D S H B;
        CONTEXT: P1Home P2Home P3Home P4Home P5Home P6Home ContextFlags MxCsr SegCs SegDs SegEs SegFs SegGs SegSs EFlags Dr0 Dr1 Dr2 Dr3 Dr6 Dr7 Rax Rcx Rdx Rbx Rsp Rbp Rsi Rdi R8 R9 R10 R11 R12 R13 R14 R15 Rip VectorRegister VectorControl DebugControl LastBranchToRip LastBranchFromRip LastExceptionToRip LastExceptionFromRip;
        CPU_INFORMATION: X86CpuInfo OtherCpuInfo;
        CREATE_PROCESS_DEBUG_INFO: hFile hProcess hThread lpBaseOfImage dwDebugInfoFileOffset nDebugInfoSize lpThreadLocalBase lpStartAddress lpImageName fUnicode;
        CREATE_THREAD_DEBUG_INFO: hThread lpThreadLocalBase lpStartAddress;
        DEBUG_EVENT: dwDebugEventCode dwProcessId dwThreadId u;
        DISPATCHER_CONTEXT: ControlPc ImageBase FunctionEntry EstablisherFrame TargetIp ContextRecord LanguageHandler HandlerData HistoryTable ScopeIndex Fill0;
        EXCEPTION_DEBUG_INFO: ExceptionRecord dwFirstChance;
        EXCEPTION_POINTERS: ExceptionRecord ContextRecord;
        EXCEPTION_RECORD: ExceptionCode ExceptionFlags ExceptionRecord ExceptionAddress NumberParameters ExceptionInformation;
        EXCEPTION_RECORD32: ExceptionCode ExceptionFlags ExceptionRecord ExceptionAddress NumberParameters ExceptionInformation;
        EXCEPTION_RECORD64: ExceptionCode ExceptionFlags ExceptionRecord ExceptionAddress NumberParameters __unusedAlignment ExceptionInformation;
        EXIT_PROCESS_DEBUG_INFO: dwExitCode;
        EXIT_THREAD_DEBUG_INFO: dwExitCode;
        FPO_DATA: ulOffStart cbProcSize cdwLocals cdwParams;
        IMAGEHLP_LINE64: SizeOfStruct Key LineNumber FileName Address;
        IMAGEHLP_MODULE64: SizeOfStruct BaseOfImage ImageSize TimeDateStamp CheckSum NumSyms SymType ModuleName ImageName LoadedImageName LoadedPdbName CVSig CVData PdbSig PdbSig70 PdbAge PdbUnmatched DbgUnmatched LineNumbers GlobalSymbols TypeInfo SourceIndexed Publics MachineType Reserved;
        IMAGEHLP_MODULEW64: SizeOfStruct BaseOfImage ImageSize TimeDateStamp CheckSum NumSyms SymType ModuleName ImageName LoadedImageName LoadedPdbName CVSig CVData PdbSig PdbSig70 PdbAge PdbUnmatched DbgUnmatched LineNumbers GlobalSymbols TypeInfo SourceIndexed Publics MachineType Reserved;
        IMAGEHLP_SYMBOL64: SizeOfStruct Address Size Flags MaxNameLength Name;
        IMAGE_COFF_SYMBOLS_HEADER: NumberOfSymbols LvaToFirstSymbol NumberOfLinenumbers LvaToFirstLinenumber RvaToFirstByteOfCode RvaToLastByteOfCode RvaToFirstByteOfData RvaToLastByteOfData;
        IMAGE_COR20_HEADER: cb MajorRuntimeVersion MinorRuntimeVersion MetaData Flags Resources StrongNameSignature CodeManagerTable VTableFixups ExportAddressTableJumps ManagedNativeHeader;
        IMAGE_DATA_DIRECTORY: VirtualAddress Size;
        IMAGE_DEBUG_DIRECTORY: Characteristics TimeDateStamp MajorVersion MinorVersion Type SizeOfData AddressOfRawData PointerToRawData;
        IMAGE_FILE_HEADER: Machine NumberOfSections TimeDateStamp PointerToSymbolTable NumberOfSymbols SizeOfOptionalHeader Characteristics;
        IMAGE_FUNCTION_ENTRY: StartingAddress EndingAddress EndOfPrologue;
        IMAGE_LOAD_CONFIG_CODE_INTEGRITY: Flags Catalog CatalogOffset Reserved;
        IMAGE_LOAD_CONFIG_DIRECTORY32: Size TimeDateStamp MajorVersion MinorVersion GlobalFlagsClear GlobalFlagsSet CriticalSectionDefaultTimeout DeCommitFreeBlockThreshold DeCommitTotalFreeThreshold LockPrefixTable MaximumAllocationSize VirtualMemoryThreshold ProcessHeapFlags ProcessAffinityMask CSDVersion DependentLoadFlags EditList SecurityCookie SEHandlerTable SEHandlerCount GuardCFCheckFunctionPointer GuardCFDispatchFunctionPointer GuardCFFunctionTable GuardCFFunctionCount GuardFlags CodeIntegrity GuardAddressTakenIatEntryTable GuardAddressTakenIatEntryCount GuardLongJumpTargetTable GuardLongJumpTargetCount DynamicValueRelocTable CHPEMetadataPointer GuardRFFailureRoutine GuardRFFailureRoutineFunctionPointer DynamicValueRelocTableOffset DynamicValueRelocTableSection Reserved2 GuardRFVerifyStackPointerFunctionPointer HotPatchTableOffset Reserved3 EnclaveConfigurationPointer VolatileMetadataPointer GuardEHContinuationTable GuardEHContinuationCount GuardXFGCheckFunctionPointer GuardXFGDispatchFunctionPointer GuardXFGTableDispatchFunctionPointer CastGuardOsDeterminedFailureMode GuardMemcpyFunctionPointer;
        IMAGE_LOAD_CONFIG_DIRECTORY64: Size TimeDateStamp MajorVersion MinorVersion GlobalFlagsClear GlobalFlagsSet CriticalSectionDefaultTimeout DeCommitFreeBlockThreshold DeCommitTotalFreeThreshold LockPrefixTable MaximumAllocationSize VirtualMemoryThreshold ProcessAffinityMask ProcessHeapFlags CSDVersion DependentLoadFlags EditList SecurityCookie SEHandlerTable SEHandlerCount GuardCFCheckFunctionPointer GuardCFDispatchFunctionPointer GuardCFFunctionTable GuardCFFunctionCount GuardFlags CodeIntegrity GuardAddressTakenIatEntryTable GuardAddressTakenIatEntryCount GuardLongJumpTargetTable GuardLongJumpTargetCount DynamicValueRelocTable CHPEMetadataPointer GuardRFFailureRoutine GuardRFFailureRoutineFunctionPointer DynamicValueRelocTableOffset DynamicValueRelocTableSection Reserved2 GuardRFVerifyStackPointerFunctionPointer HotPatchTableOffset Reserved3 EnclaveConfigurationPointer VolatileMetadataPointer GuardEHContinuationTable GuardEHContinuationCount GuardXFGCheckFunctionPointer GuardXFGDispatchFunctionPointer GuardXFGTableDispatchFunctionPointer CastGuardOsDeterminedFailureMode GuardMemcpyFunctionPointer;
        IMAGE_NT_HEADERS32: Signature FileHeader OptionalHeader;
        IMAGE_NT_HEADERS64: Signature FileHeader OptionalHeader;
        IMAGE_OPTIONAL_HEADER32: Magic MajorLinkerVersion MinorLinkerVersion SizeOfCode SizeOfInitializedData SizeOfUninitializedData AddressOfEntryPoint BaseOfCode BaseOfData ImageBase SectionAlignment FileAlignment MajorOperatingSystemVersion MinorOperatingSystemVersion MajorImageVersion MinorImageVersion MajorSubsystemVersion MinorSubsystemVersion Win32VersionValue SizeOfImage SizeOfHeaders CheckSum Subsystem DllCharacteristics SizeOfStackReserve SizeOfStackCommit SizeOfHeapReserve SizeOfHeapCommit LoaderFlags NumberOfRvaAndSizes DataDirectory;
        IMAGE_OPTIONAL_HEADER64: Magic MajorLinkerVersion MinorLinkerVersion SizeOfCode SizeOfInitializedData SizeOfUninitializedData AddressOfEntryPoint BaseOfCode ImageBase SectionAlignment FileAlignment MajorOperatingSystemVersion MinorOperatingSystemVersion MajorImageVersion MinorImageVersion MajorSubsystemVersion MinorSubsystemVersion Win32VersionValue SizeOfImage SizeOfHeaders CheckSum Subsystem DllCharacteristics SizeOfStackReserve SizeOfStackCommit SizeOfHeapReserve SizeOfHeapCommit LoaderFlags NumberOfRvaAndSizes DataDirectory;
        IMAGE_ROM_HEADERS: FileHeader OptionalHeader;
        IMAGE_ROM_OPTIONAL_HEADER: Magic MajorLinkerVersion MinorLinkerVersion SizeOfCode SizeOfInitializedData SizeOfUninitializedData AddressOfEntryPoint BaseOfCode BaseOfData BaseOfBss GprMask CprMask GpValue;
        IMAGE_SECTION_HEADER: Name Misc VirtualAddress SizeOfRawData PointerToRawData PointerToRelocations PointerToLinenumbers NumberOfRelocations NumberOfLinenumbers Characteristics;
        KDHELP64: Thread ThCallbackStack ThCallbackBStore NextCallback FramePointer KiCallUserMode KeUserCallbackDispatcher SystemRangeStart KiUserExceptionDispatcher StackBase StackLimit BuildVersion RetpolineStubFunctionTableSize RetpolineStubFunctionTable RetpolineStubOffset RetpolineStubSize Reserved0;
        KNONVOLATILE_CONTEXT_POINTERS: ;
        LDT_ENTRY: LimitLow BaseLow HighWord;
        LOADED_IMAGE: ModuleName hFile MappedAddress FileHeader LastRvaSection NumberOfSections Sections Characteristics fSystemImage fDOSImage fReadOnly Version Links SizeOfImage;
        LOAD_DLL_DEBUG_INFO: hFile lpBaseOfDll dwDebugInfoFileOffset nDebugInfoSize lpImageName fUnicode;
        M128A: Low High;
        MINIDUMP_CALLBACK_INPUT: ProcessId ProcessHandle CallbackType;
        MINIDUMP_CALLBACK_OUTPUT: ;
        MINIDUMP_DIRECTORY: StreamType Location;
        MINIDUMP_EXCEPTION: ExceptionCode ExceptionFlags ExceptionRecord ExceptionAddress NumberParameters __unusedAlignment ExceptionInformation;
        MINIDUMP_EXCEPTION_INFORMATION: ThreadId ExceptionPointers ClientPointers;
        MINIDUMP_EXCEPTION_STREAM: ThreadId __alignment ExceptionRecord ThreadContext;
        MINIDUMP_HANDLE_DATA_STREAM: SizeOfHeader SizeOfDescriptor NumberOfDescriptors Reserved;
        MINIDUMP_HANDLE_DESCRIPTOR: Handle TypeNameRva ObjectNameRva Attributes GrantedAccess HandleCount PointerCount;
        MINIDUMP_HANDLE_DESCRIPTOR_2: Handle TypeNameRva ObjectNameRva Attributes GrantedAccess HandleCount PointerCount ObjectInfoRva Reserved0;
        MINIDUMP_HANDLE_OBJECT_INFORMATION: NextInfoRva InfoType SizeOfInfo;
        MINIDUMP_HANDLE_OPERATION_LIST: SizeOfHeader SizeOfEntry NumberOfEntries Reserved;
        MINIDUMP_HEADER: Signature Version NumberOfStreams StreamDirectoryRva CheckSum Flags;
        MINIDUMP_INCLUDE_MODULE_CALLBACK: BaseOfImage;
        MINIDUMP_INCLUDE_THREAD_CALLBACK: ThreadId;
        MINIDUMP_IO_CALLBACK: Handle Offset Buffer BufferBytes;
        MINIDUMP_LOCATION_DESCRIPTOR: DataSize Rva;
        MINIDUMP_LOCATION_DESCRIPTOR64: DataSize Rva;
        MINIDUMP_MEMORY64_LIST: NumberOfMemoryRanges BaseRva MemoryRanges;
        MINIDUMP_MEMORY_DESCRIPTOR: StartOfMemoryRange Memory;
        MINIDUMP_MEMORY_DESCRIPTOR64: StartOfMemoryRange DataSize;
        MINIDUMP_MEMORY_INFO: BaseAddress AllocationBase AllocationProtect __alignment1 RegionSize State Protect Type __alignment2;
        MINIDUMP_MEMORY_INFO_LIST: SizeOfHeader SizeOfEntry NumberOfEntries;
        MINIDUMP_MEMORY_LIST: NumberOfMemoryRanges MemoryRanges;
        MINIDUMP_MISC_INFO: SizeOfInfo Flags1 ProcessId ProcessCreateTime ProcessUserTime ProcessKernelTime;
        MINIDUMP_MISC_INFO_5: SizeOfInfo Flags1 ProcessId ProcessCreateTime ProcessUserTime ProcessKernelTime ProcessorMaxMhz ProcessorCurrentMhz ProcessorMhzLimit ProcessorMaxIdleState ProcessorCurrentIdleState ProcessIntegrityLevel ProcessExecuteFlags ProtectedProcess TimeZoneId TimeZone BuildString DbgBldStr XStateData ProcessCookie;
        MINIDUMP_MODULE: BaseOfImage SizeOfImage CheckSum TimeDateStamp ModuleNameRva VersionInfo CvRecord MiscRecord Reserved0 Reserved1;
        MINIDUMP_MODULE_CALLBACK: FullPath BaseOfImage SizeOfImage CheckSum TimeDateStamp VersionInfo CvRecord SizeOfCvRecord MiscRecord SizeOfMiscRecord;
        MINIDUMP_MODULE_LIST: NumberOfModules Modules;
        MINIDUMP_PROCESS_VM_COUNTERS_1: Revision PageFaultCount PeakWorkingSetSize WorkingSetSize QuotaPeakPagedPoolUsage QuotaPagedPoolUsage QuotaPeakNonPagedPoolUsage QuotaNonPagedPoolUsage PagefileUsage PeakPagefileUsage PrivateUsage;
        MINIDUMP_READ_MEMORY_FAILURE_CALLBACK: Offset Bytes FailureStatus;
        MINIDUMP_STRING: Length Buffer;
        MINIDUMP_SYSTEM_BASIC_INFORMATION: TimerResolution PageSize NumberOfPhysicalPages LowestPhysicalPageNumber HighestPhysicalPageNumber AllocationGranularity MinimumUserModeAddress MaximumUserModeAddress ActiveProcessorsAffinityMask NumberOfProcessors;
        MINIDUMP_SYSTEM_BASIC_PERFORMANCE_INFORMATION: AvailablePages CommittedPages CommitLimit PeakCommitment;
        MINIDUMP_SYSTEM_FILECACHE_INFORMATION: CurrentSize PeakSize PageFaultCount MinimumWorkingSet MaximumWorkingSet CurrentSizeIncludingTransitionInPages PeakSizeIncludingTransitionInPages TransitionRePurposeCount Flags;
        MINIDUMP_SYSTEM_INFO: ProcessorArchitecture ProcessorLevel ProcessorRevision MajorVersion MinorVersion BuildNumber PlatformId CSDVersionRva Cpu;
        MINIDUMP_SYSTEM_MEMORY_INFO_1: Revision Flags BasicInfo FileCacheInfo BasicPerfInfo PerfInfo;
        MINIDUMP_SYSTEM_PERFORMANCE_INFORMATION: IdleProcessTime IoReadTransferCount IoWriteTransferCount IoOtherTransferCount IoReadOperationCount IoWriteOperationCount IoOtherOperationCount AvailablePages CommittedPages CommitLimit PeakCommitment PageFaultCount CopyOnWriteCount TransitionCount CacheTransitionCount DemandZeroCount PageReadCount PageReadIoCount CacheReadCount CacheIoCount DirtyPagesWriteCount DirtyWriteIoCount MappedPagesWriteCount MappedWriteIoCount PagedPoolPages NonPagedPoolPages PagedPoolAllocs PagedPoolFrees NonPagedPoolAllocs NonPagedPoolFrees FreeSystemPtes ResidentSystemCodePage TotalSystemDriverPages TotalSystemCodePages NonPagedPoolLookasideHits PagedPoolLookasideHits AvailablePagedPoolPages ResidentSystemCachePage ResidentPagedPoolPage ResidentSystemDriverPage CcFastReadNoWait CcFastReadWait CcFastReadResourceMiss CcFastReadNotPossible CcFastMdlReadNoWait CcFastMdlReadWait CcFastMdlReadResourceMiss CcFastMdlReadNotPossible CcMapDataNoWait CcMapDataWait CcMapDataNoWaitMiss CcMapDataWaitMiss CcPinMappedDataCount CcPinReadNoWait CcPinReadWait CcPinReadNoWaitMiss CcPinReadWaitMiss CcCopyReadNoWait CcCopyReadWait CcCopyReadNoWaitMiss CcCopyReadWaitMiss CcMdlReadNoWait CcMdlReadWait CcMdlReadNoWaitMiss CcMdlReadWaitMiss CcReadAheadIos CcLazyWriteIos CcLazyWritePages CcDataFlushes CcDataPages ContextSwitches FirstLevelTbFills SecondLevelTbFills SystemCalls CcTotalDirtyPages CcDirtyPageThreshold ResidentAvailablePages SharedCommittedPages;
        MINIDUMP_THREAD: ThreadId SuspendCount PriorityClass Priority Teb Stack ThreadContext;
        MINIDUMP_THREAD_CALLBACK: ThreadId ThreadHandle Context SizeOfContext StackBase StackEnd;
        MINIDUMP_THREAD_EX: ThreadId SuspendCount PriorityClass Priority Teb Stack ThreadContext BackingStore;
        MINIDUMP_THREAD_EX_CALLBACK: ThreadId ThreadHandle Context SizeOfContext StackBase StackEnd BackingStoreBase BackingStoreEnd;
        MINIDUMP_THREAD_EX_LIST: NumberOfThreads Threads;
        MINIDUMP_THREAD_INFO: ThreadId DumpFlags DumpError ExitStatus CreateTime ExitTime KernelTime UserTime StartAddress Affinity;
        MINIDUMP_THREAD_INFO_LIST: SizeOfHeader SizeOfEntry NumberOfEntries;
        MINIDUMP_THREAD_LIST: NumberOfThreads Threads;
        MINIDUMP_THREAD_NAME: ThreadId RvaOfThreadName;
        MINIDUMP_THREAD_NAME_LIST: NumberOfThreadNames ThreadNames;
        MINIDUMP_TOKEN_INFO_HEADER: TokenSize TokenId TokenHandle;
        MINIDUMP_UNLOADED_MODULE: BaseOfImage SizeOfImage CheckSum TimeDateStamp ModuleNameRva;
        MINIDUMP_UNLOADED_MODULE_LIST: SizeOfHeader SizeOfEntry NumberOfEntries;
        MINIDUMP_USER_RECORD: Type Memory;
        MINIDUMP_USER_STREAM: Type BufferSize Buffer;
        MINIDUMP_USER_STREAM_INFORMATION: UserStreamCount UserStreamArray;
        MINIDUMP_VM_POST_READ_CALLBACK: Offset Buffer Size Completed Status;
        MINIDUMP_VM_PRE_READ_CALLBACK: Offset Buffer Size;
        MINIDUMP_VM_QUERY_CALLBACK: Offset;
        MODLOAD_DATA: ssize ssig data size flags;
        OUTPUT_DEBUG_STRING_INFO: lpDebugStringData fUnicode nDebugStringLength;
        RIP_INFO: dwError dwType;
        STACKFRAME64: AddrPC AddrReturn AddrFrame AddrStack AddrBStore FuncTableEntry Params Far Virtual Reserved KdHelp;
        STACKFRAME_EX: AddrPC AddrReturn AddrFrame AddrStack AddrBStore FuncTableEntry Params Far Virtual Reserved KdHelp StackFrameSize InlineFrameContext;
        SYMBOL_INFO: SizeOfStruct TypeIndex Reserved Index Size ModBase Flags Value Address Register Scope Tag NameLen MaxNameLen Name;
        SYMBOL_INFOW: SizeOfStruct TypeIndex Reserved Index Size ModBase Flags Value Address Register Scope Tag NameLen MaxNameLen Name;
        TI_FINDCHILDREN_PARAMS: Count Start ChildId;
        UNLOAD_DLL_DEBUG_INFO: lpBaseOfDll;
        UNWIND_HISTORY_TABLE: Count LocalHint GlobalHint Search Once LowAddress HighAddress Entry;
        UNWIND_HISTORY_TABLE_ENTRY: ImageBase FunctionEntry;
        WOW64_CONTEXT: ContextFlags Dr0 Dr1 Dr2 Dr3 Dr6 Dr7 FloatSave SegGs SegFs SegEs SegDs Edi Esi Ebx Edx Ecx Eax Ebp Eip SegCs EFlags Esp SegSs ExtendedRegisters;
        WOW64_FLOATING_SAVE_AREA: ControlWord StatusWord TagWord ErrorOffset ErrorSelector DataOffset DataSelector RegisterArea Cr0NpxState;
        XSAVE_AREA: LegacyState Header;
        XSAVE_AREA_HEADER: Mask CompactionMask Reserved2;
        XSAVE_FORMAT: ControlWord StatusWord TagWord Reserved1 ErrorOpcode ErrorOffset ErrorSelector Reserved2 DataOffset DataSelector Reserved3 MxCsr MxCsr_Mask FloatRegisters XmmRegisters Reserved4;
        XSTATE_CONFIGURATION: EnabledFeatures EnabledVolatileFeatures Size Features EnabledSupervisorFeatures AlignedFeatures AllFeatureSize AllFeatures EnabledUserVisibleSupervisorFeatures ExtendedFeatureDisableFeatures AllNonLargeFeatureSize Spare;
        XSTATE_CONFIG_FEATURE_MSC_INFO: SizeOfInfo ContextSize EnabledFeatures Features;
        XSTATE_CONTEXT: Mask Length Area Buffer;
        XSTATE_FEATURE: Offset Size;
    }
    Win32::System::Diagnostics::Etw {
        ENABLE_TRACE_PARAMETERS: Version EnableProperty ControlFlags SourceId EnableFilterDesc FilterDescCount;
        ETW_BUFFER_CONTEXT: LoggerId;
        EVENT_DATA_DESCRIPTOR: Ptr Size;
        EVENT_DESCRIPTOR: Id Version Channel Level Opcode Task Keyword;
        EVENT_FILTER_DESCRIPTOR: Ptr Size Type;
        EVENT_HEADER: Size HeaderType Flags EventProperty ThreadId ProcessId TimeStamp ProviderId EventDescriptor ActivityId;
        EVENT_HEADER_EXTENDED_DATA_ITEM: Reserved1 ExtType DataSize DataPtr;
        EVENT_RECORD: EventHeader BufferContext ExtendedDataCount UserDataLength ExtendedData UserData UserContext;
        EVENT_TRACE: Header InstanceId ParentInstanceId ParentGuid MofData MofLength;
        EVENT_TRACE_HEADER: Size ThreadId ProcessId TimeStamp;
        EVENT_TRACE_LOGFILEW: LogFileName LoggerName CurrentTime BuffersRead CurrentEvent LogfileHeader BufferCallback BufferSize Filled EventsLost IsKernelTrace Context;
        EVENT_TRACE_PROPERTIES: Wnode BufferSize MinimumBuffers MaximumBuffers MaximumFileSize LogFileMode FlushTimer EnableFlags NumberOfBuffers FreeBuffers EventsLost BuffersWritten LogBuffersLost RealTimeBuffersLost LoggerThreadId LogFileNameOffset LoggerNameOffset;
        TRACE_LOGFILE_HEADER: BufferSize ProviderVersion NumberOfProcessors EndTime TimerResolution MaximumFileSize LogFileMode BuffersWritten LoggerName LogFileName TimeZone BootTime PerfFreq StartTime ReservedFlags BuffersLost;
        WNODE_HEADER: BufferSize ProviderId Guid ClientContext Flags;
    }
    Win32::System::Diagnostics::ToolHelp {
        HEAPENTRY32: dwSize hHandle dwAddress dwBlockSize dwFlags dwLockCount dwResvd th32ProcessID th32HeapID;
        HEAPLIST32: dwSize th32ProcessID th32HeapID dwFlags;
        MODULEENTRY32: dwSize th32ModuleID th32ProcessID GlblcntUsage ProccntUsage modBaseAddr modBaseSize hModule szModule szExePath;
        MODULEENTRY32W: dwSize th32ModuleID th32ProcessID GlblcntUsage ProccntUsage modBaseAddr modBaseSize hModule szModule szExePath;
        PROCESSENTRY32: dwSize cntUsage th32ProcessID th32DefaultHeapID th32ModuleID cntThreads th32ParentProcessID pcPriClassBase dwFlags szExeFile;
        PROCESSENTRY32W: dwSize cntUsage th32ProcessID th32DefaultHeapID th32ModuleID cntThreads th32ParentProcessID pcPriClassBase dwFlags szExeFile;
        THREADENTRY32: dwSize cntUsage th32ThreadID th32OwnerProcessID tpBasePri tpDeltaPri dwFlags;
    }
    Win32::System::EventLog {
        EVENTLOGRECORD: Length Reserved RecordNumber TimeGenerated TimeWritten EventID EventType NumStrings EventCategory ReservedFlags ClosingRecordNumber StringOffset UserSidLength UserSidOffset DataLength DataOffset;
    }
    Win32::System::IO {
        IO_STATUS_BLOCK: Information;
        OVERLAPPED: Internal InternalHigh hEvent;
        OVERLAPPED_ENTRY: lpCompletionKey lpOverlapped Internal dwNumberOfBytesTransferred;
    }
    Win32::System::Ioctl {
        DISK_EXTENT: DiskNumber StartingOffset ExtentLength;
        DISK_GEOMETRY: Cylinders MediaType TracksPerCylinder SectorsPerTrack BytesPerSector;
        DISK_GEOMETRY_EX: Geometry DiskSize Data;
        DRIVE_LAYOUT_INFORMATION_EX: PartitionStyle PartitionCount PartitionEntry;
        DRIVE_LAYOUT_INFORMATION_GPT: DiskId StartingUsableOffset UsableLength MaxPartitionCount;
        DRIVE_LAYOUT_INFORMATION_MBR: Signature CheckSum;
        GET_LENGTH_INFORMATION: Length;
        NTFS_VOLUME_DATA_BUFFER: VolumeSerialNumber NumberSectors TotalClusters FreeClusters TotalReserved BytesPerSector BytesPerCluster BytesPerFileRecordSegment ClustersPerFileRecordSegment MftValidDataLength MftStartLcn Mft2StartLcn MftZoneStart MftZoneEnd;
        PARTITION_INFORMATION: StartingOffset PartitionLength HiddenSectors PartitionNumber PartitionType BootIndicator RecognizedPartition RewritePartition;
        PARTITION_INFORMATION_EX: PartitionStyle StartingOffset PartitionLength PartitionNumber RewritePartition IsServicePartition;
        PARTITION_INFORMATION_GPT: PartitionType PartitionId Attributes Name;
        PARTITION_INFORMATION_MBR: PartitionType BootIndicator RecognizedPartition HiddenSectors PartitionId;
        STORAGE_DEVICE_DESCRIPTOR: Version Size DeviceType DeviceTypeModifier RemovableMedia CommandQueueing VendorIdOffset ProductIdOffset ProductRevisionOffset SerialNumberOffset BusType RawPropertiesLength RawDeviceProperties;
        STORAGE_DEVICE_NUMBER: DeviceType DeviceNumber PartitionNumber;
        STORAGE_PROPERTY_QUERY: PropertyId QueryType AdditionalParameters;
        USN_JOURNAL_DATA_V0: UsnJournalID FirstUsn NextUsn LowestValidUsn MaxUsn MaximumSize AllocationDelta;
        USN_RECORD_V2: RecordLength MajorVersion MinorVersion FileReferenceNumber ParentFileReferenceNumber Usn TimeStamp Reason SourceInfo SecurityId FileAttributes FileNameLength FileNameOffset FileName;
        USN_RECORD_V3: RecordLength MajorVersion MinorVersion FileReferenceNumber ParentFileReferenceNumber Usn TimeStamp Reason SourceInfo SecurityId FileAttributes FileNameLength FileNameOffset FileName;
        VOLUME_DISK_EXTENTS: NumberOfDiskExtents Extents;
    }
    Win32::System::JobObjects {
        JOBOBJECT_ASSOCIATE_COMPLETION_PORT: CompletionKey CompletionPort;
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION: TotalUserTime TotalKernelTime ThisPeriodTotalUserTime ThisPeriodTotalKernelTime TotalPageFaultCount TotalProcesses ActiveProcesses TotalTerminatedProcesses;
        JOBOBJECT_BASIC_LIMIT_INFORMATION: PerProcessUserTimeLimit PerJobUserTimeLimit LimitFlags MinimumWorkingSetSize MaximumWorkingSetSize ActiveProcessLimit Affinity PriorityClass SchedulingClass;
        JOBOBJECT_BASIC_PROCESS_ID_LIST: NumberOfAssignedProcesses NumberOfProcessIdsInList ProcessIdList;
        JOBOBJECT_BASIC_UI_RESTRICTIONS: UIRestrictionsClass;
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION: BasicLimitInformation IoInfo ProcessMemoryLimit JobMemoryLimit PeakProcessMemoryUsed PeakJobMemoryUsed;
    }
    Win32::System::Kernel {
        EXCEPTION_REGISTRATION_RECORD: Next Handler;
        LIST_ENTRY: Flink Blink;
        LIST_ENTRY32: Flink Blink;
        LIST_ENTRY64: Flink Blink;
        NT_TIB: ExceptionList StackBase StackLimit SubSystemTib ArbitraryUserPointer;
        PROCESSOR_NUMBER: Group Number Reserved;
        RTL_BALANCED_NODE: ;
        SINGLE_LIST_ENTRY: Next;
        SLIST_ENTRY: Next;
        SLIST_HEADER: HeaderX64;
        STRING: Length MaximumLength Buffer;
        STRING32: Length MaximumLength Buffer;
        STRING64: Length MaximumLength Buffer;
    }
    Win32::System::Memory {
        CFG_CALL_TARGET_INFO: Offset Flags;
        MEMORY_BASIC_INFORMATION: BaseAddress AllocationBase AllocationProtect PartitionId RegionSize State Protect Type;
        MEMORY_BASIC_INFORMATION32: BaseAddress AllocationBase AllocationProtect RegionSize State Protect Type;
        MEMORY_BASIC_INFORMATION64: BaseAddress AllocationBase AllocationProtect __alignment1 RegionSize State Protect Type __alignment2;
        PROCESS_HEAP_ENTRY: lpData cbData cbOverhead iRegionIndex wFlags;
        WIN32_MEMORY_RANGE_ENTRY: VirtualAddress NumberOfBytes;
    }
    Win32::System::Ole {
        CAUUID: cElems pElems;
        OBJECTDESCRIPTOR: cbSize clsid dwDrawAspect sizel pointl dwStatus dwFullUserTypeName dwSrcOfCopy;
        PARAMDESC: pparamdescex wParamFlags;
    }
    Win32::System::Power {
        SYSTEM_POWER_STATUS: ACLineStatus BatteryFlag BatteryLifePercent SystemStatusFlag BatteryLifeTime BatteryFullLifeTime;
    }
    Win32::System::ProcessStatus {
        MODULEINFO: lpBaseOfDll SizeOfImage EntryPoint;
        PERFORMANCE_INFORMATION: cb CommitTotal CommitLimit CommitPeak PhysicalTotal PhysicalAvailable SystemCache KernelTotal KernelPaged KernelNonpaged PageSize HandleCount ProcessCount ThreadCount;
        PROCESS_MEMORY_COUNTERS: cb PageFaultCount PeakWorkingSetSize WorkingSetSize QuotaPeakPagedPoolUsage QuotaPagedPoolUsage QuotaPeakNonPagedPoolUsage QuotaNonPagedPoolUsage PagefileUsage PeakPagefileUsage;
        PROCESS_MEMORY_COUNTERS_EX: cb PageFaultCount PeakWorkingSetSize WorkingSetSize QuotaPeakPagedPoolUsage QuotaPagedPoolUsage QuotaPeakNonPagedPoolUsage QuotaNonPagedPoolUsage PagefileUsage PeakPagefileUsage PrivateUsage;
        PSAPI_WORKING_SET_EX_BLOCK: Flags;
        PSAPI_WORKING_SET_EX_INFORMATION: VirtualAddress VirtualAttributes;
    }
    Win32::System::Rpc {
        GENERIC_BINDING_ROUTINE_PAIR: pfnBind pfnUnbind;
        MIDL_SERVER_INFO: pStubDesc DispatchTable ProcString FmtStringOffset ThunkTable pTransferSyntax nCount pSyntaxInfo;
        MIDL_STUBLESS_PROXY_INFO: pStubDesc ProcFormatString FormatStringOffset pTransferSyntax nCount pSyntaxInfo;
        MIDL_STUB_DESC: RpcInterfaceInformation pfnAllocate pfnFree IMPLICIT_HANDLE_INFO apfnNdrRundownRoutines aGenericBindingRoutinePairs apfnExprEval aXmitQuintuple pFormatTypes fCheckBounds Version pMallocFreeStruct MIDLVersion CommFaultOffsets aUserMarshalQuadruple NotifyRoutineTable mFlags CsRoutineTables ProxyServerInfo pExprInfo;
        RPC_CLIENT_INTERFACE: Length InterfaceId TransferSyntax DispatchTable RpcProtseqEndpointCount RpcProtseqEndpoint Reserved InterpreterInfo Flags;
        RPC_DISPATCH_TABLE: DispatchTableCount DispatchTable Reserved;
        RPC_MESSAGE: Handle DataRepresentation Buffer BufferLength ProcNum TransferSyntax RpcInterfaceInformation ReservedForRuntime ManagerEpv ImportContext RpcFlags;
        RPC_PROTSEQ_ENDPOINT: RpcProtocolSequence Endpoint;
        RPC_SERVER_INTERFACE: Length InterfaceId TransferSyntax DispatchTable RpcProtseqEndpointCount RpcProtseqEndpoint DefaultManagerEpv InterpreterInfo Flags;
        RPC_SYNTAX_IDENTIFIER: SyntaxGUID SyntaxVersion;
        RPC_VERSION: MajorVersion MinorVersion;
        SEC_WINNT_AUTH_IDENTITY_W: User UserLength Domain DomainLength Password PasswordLength Flags;
    }
    Win32::System::Services {
        ENUM_SERVICE_STATUSW: lpServiceName lpDisplayName ServiceStatus;
        ENUM_SERVICE_STATUS_PROCESSW: lpServiceName lpDisplayName ServiceStatusProcess;
        QUERY_SERVICE_CONFIGA: dwServiceType dwStartType dwErrorControl lpBinaryPathName lpLoadOrderGroup dwTagId lpDependencies lpServiceStartName lpDisplayName;
        QUERY_SERVICE_CONFIGW: dwServiceType dwStartType dwErrorControl lpBinaryPathName lpLoadOrderGroup dwTagId lpDependencies lpServiceStartName lpDisplayName;
        SC_ACTION: Type Delay;
        SERVICE_DESCRIPTIONW: lpDescription;
        SERVICE_FAILURE_ACTIONSW: dwResetPeriod lpRebootMsg lpCommand cActions lpsaActions;
        SERVICE_NOTIFY_2W: dwVersion pfnNotifyCallback pContext dwNotificationStatus ServiceStatus dwNotificationTriggered pszServiceNames;
        SERVICE_STATUS: dwServiceType dwCurrentState dwControlsAccepted dwWin32ExitCode dwServiceSpecificExitCode dwCheckPoint dwWaitHint;
        SERVICE_STATUS_PROCESS: dwServiceType dwCurrentState dwControlsAccepted dwWin32ExitCode dwServiceSpecificExitCode dwCheckPoint dwWaitHint dwProcessId dwServiceFlags;
        SERVICE_TABLE_ENTRYA: lpServiceName lpServiceProc;
        SERVICE_TABLE_ENTRYW: lpServiceName lpServiceProc;
    }
    Win32::System::SystemInformation {
        CACHE_DESCRIPTOR: Level Associativity LineSize Size Type;
        CACHE_RELATIONSHIP: Level Associativity LineSize CacheSize Type Reserved GroupCount;
        GROUP_AFFINITY: Mask Group Reserved;
        GROUP_RELATIONSHIP: MaximumGroupCount ActiveGroupCount Reserved GroupInfo;
        MEMORYSTATUS: dwLength dwMemoryLoad dwTotalPhys dwAvailPhys dwTotalPageFile dwAvailPageFile dwTotalVirtual dwAvailVirtual;
        MEMORYSTATUSEX: dwLength dwMemoryLoad ullTotalPhys ullAvailPhys ullTotalPageFile ullAvailPageFile ullTotalVirtual ullAvailVirtual ullAvailExtendedVirtual;
        NUMA_NODE_RELATIONSHIP: NodeNumber Reserved GroupCount;
        OSVERSIONINFOA: dwOSVersionInfoSize dwMajorVersion dwMinorVersion dwBuildNumber dwPlatformId szCSDVersion;
        OSVERSIONINFOEXA: dwOSVersionInfoSize dwMajorVersion dwMinorVersion dwBuildNumber dwPlatformId szCSDVersion wServicePackMajor wServicePackMinor wSuiteMask wProductType wReserved;
        OSVERSIONINFOEXW: dwOSVersionInfoSize dwMajorVersion dwMinorVersion dwBuildNumber dwPlatformId szCSDVersion wServicePackMajor wServicePackMinor wSuiteMask wProductType wReserved;
        OSVERSIONINFOW: dwOSVersionInfoSize dwMajorVersion dwMinorVersion dwBuildNumber dwPlatformId szCSDVersion;
        PROCESSOR_GROUP_INFO: MaximumProcessorCount ActiveProcessorCount Reserved ActiveProcessorMask;
        PROCESSOR_RELATIONSHIP: Flags EfficiencyClass Reserved GroupCount GroupMask;
        SYSTEM_INFO: dwPageSize lpMinimumApplicationAddress lpMaximumApplicationAddress dwActiveProcessorMask dwNumberOfProcessors dwProcessorType dwAllocationGranularity wProcessorLevel wProcessorRevision;
        SYSTEM_LOGICAL_PROCESSOR_INFORMATION: ProcessorMask Relationship;
        SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX: Relationship Size;
    }
    Win32::System::SystemServices {
        ANON_OBJECT_HEADER: Sig1 Sig2 Version Machine TimeDateStamp ClassID SizeOfData;
        ANON_OBJECT_HEADER_BIGOBJ: Sig1 Sig2 Version Machine TimeDateStamp ClassID SizeOfData Flags MetaDataSize MetaDataOffset NumberOfSections PointerToSymbolTable NumberOfSymbols;
        IMAGE_ARCHITECTURE_HEADER: FirstEntryRVA;
        IMAGE_ARCHIVE_MEMBER_HEADER: Name Date UserID GroupID Mode Size EndHeader;
        IMAGE_ARM64_RUNTIME_FUNCTION_ENTRY_XDATA: HeaderData;
        IMAGE_ARM_RUNTIME_FUNCTION_ENTRY: BeginAddress;
        IMAGE_AUX_SYMBOL: Sym File Section TokenDef CRC;
        IMAGE_AUX_SYMBOL_TOKEN_DEF: bAuxType bReserved SymbolTableIndex rgbReserved;
        IMAGE_BASE_RELOCATION: VirtualAddress SizeOfBlock;
        IMAGE_BDD_DYNAMIC_RELOCATION: Left Right Value;
        IMAGE_BDD_INFO: Version BDDSize;
        IMAGE_BOUND_FORWARDER_REF: TimeDateStamp OffsetModuleName Reserved;
        IMAGE_BOUND_IMPORT_DESCRIPTOR: TimeDateStamp OffsetModuleName NumberOfModuleForwarderRefs;
        IMAGE_CE_RUNTIME_FUNCTION_ENTRY: FuncStart;
        IMAGE_DEBUG_MISC: DataType Length Unicode Reserved Data;
        IMAGE_DOS_HEADER: e_magic e_cblp e_cp e_crlc e_cparhdr e_minalloc e_maxalloc e_ss e_sp e_csum e_ip e_cs e_lfarlc e_ovno e_res e_oemid e_oeminfo e_res2 e_lfanew;
        IMAGE_DYNAMIC_RELOCATION32: Symbol BaseRelocSize;
        IMAGE_DYNAMIC_RELOCATION32_V2: HeaderSize FixupInfoSize Symbol SymbolGroup Flags;
        IMAGE_DYNAMIC_RELOCATION64: Symbol BaseRelocSize;
        IMAGE_DYNAMIC_RELOCATION64_V2: HeaderSize FixupInfoSize Symbol SymbolGroup Flags;
        IMAGE_DYNAMIC_RELOCATION_TABLE: Version Size;
        IMAGE_EXPORT_DIRECTORY: Characteristics TimeDateStamp MajorVersion MinorVersion Name Base NumberOfFunctions NumberOfNames AddressOfFunctions AddressOfNames AddressOfNameOrdinals;
        IMAGE_FUNCTION_OVERRIDE_HEADER: FuncOverrideSize;
        IMAGE_HOT_PATCH_BASE: SequenceNumber Flags OriginalTimeDateStamp OriginalCheckSum CodeIntegrityInfo CodeIntegritySize PatchTable BufferOffset;
        IMAGE_HOT_PATCH_HASHES: SHA256 SHA1;
        IMAGE_HOT_PATCH_INFO: Version Size SequenceNumber BaseImageList BaseImageCount BufferOffset ExtraPatchSize;
        IMAGE_IMPORT_BY_NAME: Hint Name;
        IMAGE_IMPORT_CONTROL_TRANSFER_DYNAMIC_RELOCATION: ;
        IMAGE_IMPORT_DESCRIPTOR: TimeDateStamp ForwarderChain Name FirstThunk;
        IMAGE_INDIR_CONTROL_TRANSFER_DYNAMIC_RELOCATION: ;
        IMAGE_LINENUMBER: Type Linenumber;
        IMAGE_OS2_HEADER: ne_magic ne_ver ne_rev ne_enttab ne_cbenttab ne_crc ne_flags ne_autodata ne_heap ne_stack ne_csip ne_sssp ne_cseg ne_cmod ne_cbnrestab ne_segtab ne_rsrctab ne_restab ne_modtab ne_imptab ne_nrestab ne_cmovent ne_align ne_cres ne_exetyp ne_flagsothers ne_pretthunks ne_psegrefbytes ne_swaparea ne_expver;
        IMAGE_RELOCATION: SymbolTableIndex Type;
        IMAGE_RESOURCE_DATA_ENTRY: OffsetToData Size CodePage Reserved;
        IMAGE_RESOURCE_DIRECTORY: Characteristics TimeDateStamp MajorVersion MinorVersion NumberOfNamedEntries NumberOfIdEntries;
        IMAGE_RESOURCE_DIRECTORY_ENTRY: ;
        IMAGE_RESOURCE_DIRECTORY_STRING: Length NameString;
        IMAGE_RESOURCE_DIR_STRING_U: Length NameString;
        IMAGE_SEPARATE_DEBUG_HEADER: Signature Flags Machine Characteristics TimeDateStamp CheckSum ImageBase SizeOfImage NumberOfSections ExportedNamesSize DebugDirectorySize SectionAlignment Reserved;
        IMAGE_SWITCHTABLE_BRANCH_DYNAMIC_RELOCATION: ;
        IMAGE_SYMBOL: N Value SectionNumber Type StorageClass NumberOfAuxSymbols;
        IMAGE_SYMBOL_EX: N Value SectionNumber Type StorageClass NumberOfAuxSymbols;
        IMAGE_TLS_DIRECTORY32: StartAddressOfRawData EndAddressOfRawData AddressOfIndex AddressOfCallBacks SizeOfZeroFill;
        IMAGE_TLS_DIRECTORY64: StartAddressOfRawData EndAddressOfRawData AddressOfIndex AddressOfCallBacks SizeOfZeroFill;
        IMAGE_VXD_HEADER: e32_magic e32_border e32_worder e32_level e32_cpu e32_os e32_ver e32_mflags e32_mpages e32_startobj e32_eip e32_stackobj e32_esp e32_pagesize e32_lastpagesize e32_fixupsize e32_fixupsum e32_ldrsize e32_ldrsum e32_objtab e32_objcnt e32_objmap e32_itermap e32_rsrctab e32_rsrccnt e32_restab e32_enttab e32_dirtab e32_dircnt e32_fpagetab e32_frectab e32_impmod e32_impmodcnt e32_impproc e32_pagesum e32_datapage e32_preload e32_nrestab e32_cbnrestab e32_nressum e32_autodata e32_debuginfo e32_debuglen e32_instpreload e32_instdemand e32_heapsize e32_res3 e32_winresoff e32_winreslen e32_devid e32_ddkver;
        IMPORT_OBJECT_HEADER: Sig1 Sig2 Version Machine TimeDateStamp SizeOfData;
        NON_PAGED_DEBUG_INFO: Signature Flags Size Machine Characteristics TimeDateStamp CheckSum SizeOfImage ImageBase;
        NT_TIB32: ExceptionList StackBase StackLimit SubSystemTib ArbitraryUserPointer;
        NT_TIB64: ExceptionList StackBase StackLimit SubSystemTib ArbitraryUserPointer;
        PROCESS_MITIGATION_ASLR_POLICY: ;
        PROCESS_MITIGATION_BINARY_SIGNATURE_POLICY: ;
        PROCESS_MITIGATION_CONTROL_FLOW_GUARD_POLICY: ;
        PROCESS_MITIGATION_DEP_POLICY: Permanent;
        PROCESS_MITIGATION_DYNAMIC_CODE_POLICY: ;
        PROCESS_MITIGATION_IMAGE_LOAD_POLICY: ;
    }
    Win32::System::Threading {
        APP_MEMORY_INFORMATION: AvailableCommit PrivateCommitUsage PeakPrivateCommitUsage TotalCommitUsage;
        IO_COUNTERS: ReadOperationCount WriteOperationCount OtherOperationCount ReadTransferCount WriteTransferCount OtherTransferCount;
        PEB: BeingDebugged Ldr ProcessParameters AtlThunkSListPtr AtlThunkSListPtr32 PostProcessInitRoutine SessionId;
        PEB_LDR_DATA: InMemoryOrderModuleList;
        PROCESS_BASIC_INFORMATION: ExitStatus PebBaseAddress AffinityMask BasePriority UniqueProcessId InheritedFromUniqueProcessId;
        PROCESS_INFORMATION: hProcess hThread dwProcessId dwThreadId;
        REASON_CONTEXT: Version Flags Reason;
        RTL_USER_PROCESS_PARAMETERS: ImagePathName CommandLine;
        STARTUPINFOA: cb lpReserved lpDesktop lpTitle dwX dwY dwXSize dwYSize dwXCountChars dwYCountChars dwFillAttribute dwFlags wShowWindow cbReserved2 lpReserved2 hStdInput hStdOutput hStdError;
        STARTUPINFOEXA: StartupInfo lpAttributeList;
        STARTUPINFOEXW: StartupInfo lpAttributeList;
        STARTUPINFOW: cb lpReserved lpDesktop lpTitle dwX dwY dwXSize dwYSize dwXCountChars dwYCountChars dwFillAttribute dwFlags wShowWindow cbReserved2 lpReserved2 hStdInput hStdOutput hStdError;
        TEB: ProcessEnvironmentBlock TlsSlots ReservedForOle TlsExpansionSlots;
        TP_CALLBACK_ENVIRON_V3: Version Pool CleanupGroup CleanupGroupCancelCallback RaceDll ActivationContext FinalizationCallback u CallbackPriority Size;
        TP_POOL_STACK_INFORMATION: StackReserve StackCommit;
    }
    Win32::System::Time {
        DYNAMIC_TIME_ZONE_INFORMATION: Bias StandardName StandardDate StandardBias DaylightName DaylightDate DaylightBias TimeZoneKeyName DynamicDaylightTimeDisabled;
        TIME_ZONE_INFORMATION: Bias StandardName StandardDate StandardBias DaylightName DaylightDate DaylightBias;
    }
    Win32::System::Variant {
        VARIANT: ;
    }
    Win32::System::WindowsProgramming {
        ACTCTX_SECTION_KEYED_DATA_ASSEMBLY_METADATA: lpInformation lpSectionBase ulSectionLength lpSectionGlobalDataBase ulSectionGlobalDataLength;
        CLIENT_ID: UniqueProcess UniqueThread;
        IMAGE_DELAYLOAD_DESCRIPTOR: Attributes DllNameRVA ModuleHandleRVA ImportAddressTableRVA ImportNameTableRVA BoundImportAddressTableRVA UnloadInformationTableRVA TimeDateStamp;
        IMAGE_THUNK_DATA32: u1;
        IMAGE_THUNK_DATA64: u1;
        LDR_DATA_TABLE_ENTRY: InMemoryOrderLinks DllBase FullDllName TimeDateStamp;
        PUBLIC_OBJECT_BASIC_INFORMATION: Attributes GrantedAccess HandleCount PointerCount Reserved;
        PUBLIC_OBJECT_TYPE_INFORMATION: TypeName Reserved;
        SYSTEM_BASIC_INFORMATION: NumberOfProcessors;
        SYSTEM_CODEINTEGRITY_INFORMATION: Length CodeIntegrityOptions;
        SYSTEM_PROCESS_INFORMATION: NextEntryOffset NumberOfThreads ImageName BasePriority UniqueProcessId HandleCount SessionId PeakVirtualSize VirtualSize PeakWorkingSetSize WorkingSetSize QuotaPagedPoolUsage QuotaNonPagedPoolUsage PagefileUsage PeakPagefileUsage PrivatePageCount;
        SYSTEM_THREAD_INFORMATION: StartAddress ClientId Priority BasePriority ThreadState WaitReason;
        SYSTEM_TIMEOFDAY_INFORMATION: ;
    }
    Win32::UI::Controls {
        DRAWITEMSTRUCT: CtlType CtlID itemID itemAction itemState hwndItem hDC rcItem itemData;
        INITCOMMONCONTROLSEX: dwSize dwICC;
        LVCOLUMNW: mask fmt cx pszText cchTextMax iSubItem iImage iOrder cxMin cxDefault cxIdeal;
        LVITEMW: mask iItem iSubItem state stateMask pszText cchTextMax iImage lParam iIndent iGroupId cColumns puColumns piColFmt iGroup;
        MEASUREITEMSTRUCT: CtlType CtlID itemID itemWidth itemHeight itemData;
        NMHDR: hwndFrom idFrom code;
        TBBUTTON: iBitmap idCommand fsState fsStyle bReserved dwData iString;
        TCITEMW: mask dwState dwStateMask pszText cchTextMax iImage lParam;
        TVITEMW: mask hItem state stateMask pszText cchTextMax iImage iSelectedImage cChildren lParam;
    }
    Win32::UI::Controls::Dialogs {
        CHOOSECOLORW: lStructSize hwndOwner hInstance rgbResult lpCustColors Flags lCustData lpfnHook lpTemplateName;
        OPENFILENAMEA: lStructSize hwndOwner hInstance lpstrFilter lpstrCustomFilter nMaxCustFilter nFilterIndex lpstrFile nMaxFile lpstrFileTitle nMaxFileTitle lpstrInitialDir lpstrTitle Flags nFileOffset nFileExtension lpstrDefExt lCustData lpfnHook lpTemplateName pvReserved dwReserved FlagsEx;
        OPENFILENAMEW: lStructSize hwndOwner hInstance lpstrFilter lpstrCustomFilter nMaxCustFilter nFilterIndex lpstrFile nMaxFile lpstrFileTitle nMaxFileTitle lpstrInitialDir lpstrTitle Flags nFileOffset nFileExtension lpstrDefExt lCustData lpfnHook lpTemplateName pvReserved dwReserved FlagsEx;
    }
    Win32::UI::Input {
        RAWHID: dwSizeHid dwCount bRawData;
        RAWINPUT: header data;
        RAWINPUTDEVICE: usUsagePage usUsage dwFlags hwndTarget;
        RAWINPUTHEADER: dwType dwSize hDevice wParam;
        RAWKEYBOARD: MakeCode Flags Reserved VKey Message ExtraInformation;
        RAWMOUSE: usFlags ulRawButtons lLastX lLastY ulExtraInformation;
        RID_DEVICE_INFO: cbSize dwType;
        RID_DEVICE_INFO_HID: dwVendorId dwProductId dwVersionNumber usUsagePage usUsage;
        RID_DEVICE_INFO_KEYBOARD: dwType dwSubType dwKeyboardMode dwNumberOfFunctionKeys dwNumberOfIndicators dwNumberOfKeysTotal;
        RID_DEVICE_INFO_MOUSE: dwId dwNumberOfButtons dwSampleRate fHasHorizontalWheel;
    }
    Win32::UI::Input::KeyboardAndMouse {
        HARDWAREINPUT: uMsg wParamL wParamH;
        INPUT: ;
        KEYBDINPUT: wVk wScan dwFlags time dwExtraInfo;
        LASTINPUTINFO: cbSize dwTime;
        MOUSEINPUT: dx dy mouseData dwFlags time dwExtraInfo;
        TRACKMOUSEEVENT: cbSize dwFlags hwndTrack dwHoverTime;
    }
    Win32::UI::Shell {
        BROWSEINFOW: hwndOwner pidlRoot pszDisplayName lpszTitle ulFlags lpfn lParam iImage;
        DROPFILES: pFiles pt fNC fWide;
        NOTIFYICONDATAA: cbSize hWnd uID uFlags uCallbackMessage hIcon szTip dwState dwStateMask szInfo szInfoTitle dwInfoFlags guidItem hBalloonIcon;
        NOTIFYICONDATAW: cbSize hWnd uID uFlags uCallbackMessage hIcon szTip dwState dwStateMask szInfo szInfoTitle dwInfoFlags guidItem hBalloonIcon;
        SHELLEXECUTEINFOA: cbSize fMask hwnd lpVerb lpFile lpParameters lpDirectory nShow hInstApp lpIDList lpClass hkeyClass dwHotKey hProcess;
        SHELLEXECUTEINFOW: cbSize fMask hwnd lpVerb lpFile lpParameters lpDirectory nShow hInstApp lpIDList lpClass hkeyClass dwHotKey hProcess;
        SHFILEINFOA: hIcon iIcon dwAttributes szDisplayName szTypeName;
        SHFILEINFOW: hIcon iIcon dwAttributes szDisplayName szTypeName;
        SHFILEOPSTRUCTW: hwnd wFunc pFrom pTo fFlags fAnyOperationsAborted hNameMappings lpszProgressTitle;
    }
    Win32::UI::Shell::Common {
        ITEMIDLIST: mkid;
        SHITEMID: cb abID;
    }
    Win32::UI::WindowsAndMessaging {
        ACCEL: fVirt key cmd;
        ANIMATIONINFO: cbSize iMinAnimate;
        CBT_CREATEWNDW: lpcs hwndInsertAfter;
        CREATESTRUCTA: lpCreateParams hInstance hMenu hwndParent cy cx y x style lpszName lpszClass dwExStyle;
        CREATESTRUCTW: lpCreateParams hInstance hMenu hwndParent cy cx y x style lpszName lpszClass dwExStyle;
        CURSORINFO: cbSize flags hCursor ptScreenPos;
        CWPRETSTRUCT: lResult lParam wParam message hwnd;
        CWPSTRUCT: lParam wParam message hwnd;
        DLGITEMTEMPLATE: style dwExtendedStyle x y cx cy id;
        DLGTEMPLATE: style dwExtendedStyle cdit x y cx cy;
        EVENTMSG: message paramL paramH time hwnd;
        GUITHREADINFO: cbSize flags hwndActive hwndFocus hwndCapture hwndMenuOwner hwndMoveSize hwndCaret rcCaret;
        ICONINFO: fIcon xHotspot yHotspot hbmMask hbmColor;
        ICONINFOEXW: cbSize fIcon xHotspot yHotspot hbmMask hbmColor wResID szModName szResName;
        KBDLLHOOKSTRUCT: vkCode scanCode flags time dwExtraInfo;
        MENUITEMINFOA: cbSize fMask fType fState wID hSubMenu hbmpChecked hbmpUnchecked dwItemData dwTypeData cch hbmpItem;
        MENUITEMINFOW: cbSize fMask fType fState wID hSubMenu hbmpChecked hbmpUnchecked dwItemData dwTypeData cch hbmpItem;
        MINMAXINFO: ptReserved ptMaxSize ptMaxPosition ptMinTrackSize ptMaxTrackSize;
        MOUSEHOOKSTRUCT: pt hwnd wHitTestCode dwExtraInfo;
        MSG: hwnd message wParam lParam time pt;
        MSGBOXPARAMSW: cbSize hwndOwner hInstance lpszText lpszCaption dwStyle lpszIcon dwContextHelpId lpfnMsgBoxCallback dwLanguageId;
        MSLLHOOKSTRUCT: pt mouseData flags time dwExtraInfo;
        NCCALCSIZE_PARAMS: rgrc lppos;
        NONCLIENTMETRICSW: cbSize iBorderWidth iScrollWidth iScrollHeight iCaptionWidth iCaptionHeight lfCaptionFont iSmCaptionWidth iSmCaptionHeight lfSmCaptionFont iMenuWidth iMenuHeight lfMenuFont lfStatusFont lfMessageFont iPaddedBorderWidth;
        SCROLLINFO: cbSize fMask nMin nMax nPage nPos nTrackPos;
        WINDOWINFO: cbSize rcWindow rcClient dwStyle dwExStyle dwWindowStatus cxWindowBorders cyWindowBorders atomWindowType wCreatorVersion;
        WINDOWPLACEMENT: length flags showCmd ptMinPosition ptMaxPosition rcNormalPosition;
        WINDOWPOS: hwnd hwndInsertAfter x y cx cy flags;
        WNDCLASSA: style lpfnWndProc cbClsExtra cbWndExtra hInstance hIcon hCursor hbrBackground lpszMenuName lpszClassName;
        WNDCLASSEXA: cbSize style lpfnWndProc cbClsExtra cbWndExtra hInstance hIcon hCursor hbrBackground lpszMenuName lpszClassName hIconSm;
        WNDCLASSEXW: cbSize style lpfnWndProc cbClsExtra cbWndExtra hInstance hIcon hCursor hbrBackground lpszMenuName lpszClassName hIconSm;
        WNDCLASSW: style lpfnWndProc cbClsExtra cbWndExtra hInstance hIcon hCursor hbrBackground lpszMenuName lpszClassName;
    }
}
