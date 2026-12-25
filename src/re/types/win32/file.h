// File formats and wire formats that headers leave out or spread around.

typedef struct IMAGE_RICH_ENTRY { USHORT BuildNumber; USHORT ProductId; DWORD UseCount; } IMAGE_RICH_ENTRY;
// Everything before "Rich" is XORed with Key, starting with the letters "DanS".
typedef struct IMAGE_RICH_HEADER { hex32 DanS; hex32 Padding[3]; IMAGE_RICH_ENTRY Entries[]; } IMAGE_RICH_HEADER;
typedef struct CV_INFO_PDB70 { char CvSignature[4]; GUID Signature; DWORD Age; char PdbFileName[]; } CV_INFO_PDB70;
typedef CV_INFO_PDB70 RSDSI;
typedef struct CV_INFO_PDB20 { char CvSignature[4]; LONG Offset; time32_t Signature; DWORD Age; char PdbFileName[]; } CV_INFO_PDB20;
typedef struct IMAGE_DEBUG_REPRO { DWORD HashLength; BYTE Hash[32]; } IMAGE_DEBUG_REPRO;
typedef struct IMAGE_DEBUG_VC_FEATURE { DWORD PreVC11; DWORD CCpp; DWORD Gs; DWORD Sdl; DWORD GuardN; } IMAGE_DEBUG_VC_FEATURE;
typedef struct IMAGE_DEBUG_POGO_ENTRY { RVA Rva; DWORD Size; char Name[]; } IMAGE_DEBUG_POGO_ENTRY;
typedef struct VS_VERSIONINFO { WORD wLength; WORD wValueLength; WORD wType; WCHAR szKey[16]; WORD Padding1; struct VS_FIXEDFILEINFO Value; } VS_VERSIONINFO;
enum __bitmask COR20_FLAGS : DWORD { COMIMAGE_FLAGS_ILONLY = 1, COMIMAGE_FLAGS_32BITREQUIRED = 2, COMIMAGE_FLAGS_IL_LIBRARY = 4, COMIMAGE_FLAGS_STRONGNAMESIGNED = 8, COMIMAGE_FLAGS_NATIVE_ENTRYPOINT = 0x10, COMIMAGE_FLAGS_TRACKDEBUGDATA = 0x10000, COMIMAGE_FLAGS_32BITPREFERRED = 0x20000 };

// Unwind data of x64 images.
enum UNWIND_OP : BYTE { UWOP_PUSH_NONVOL = 0, UWOP_ALLOC_LARGE = 1, UWOP_ALLOC_SMALL = 2, UWOP_SET_FPREG = 3, UWOP_SAVE_NONVOL = 4, UWOP_SAVE_NONVOL_FAR = 5, UWOP_EPILOG = 6, UWOP_SPARE_CODE = 7, UWOP_SAVE_XMM128 = 8, UWOP_SAVE_XMM128_FAR = 9, UWOP_PUSH_MACHFRAME = 10 };
enum __bitmask UNWIND_FLAGS : BYTE { UNW_FLAG_EHANDLER = 1, UNW_FLAG_UHANDLER = 2, UNW_FLAG_CHAININFO = 4 };
enum UNWIND_REGISTER : BYTE { RAX, RCX, RDX, RBX, RSP, RBP, RSI, RDI, R8, R9, R10, R11, R12, R13, R14, R15 };
typedef union UNWIND_CODE { struct { BYTE CodeOffset; UNWIND_OP UnwindOp : 4; BYTE OpInfo : 4; }; USHORT FrameOffset; } UNWIND_CODE;
typedef struct UNWIND_INFO { BYTE Version : 3; UNWIND_FLAGS Flags : 5; BYTE SizeOfProlog; BYTE CountOfCodes; UNWIND_REGISTER FrameRegister : 4; BYTE FrameOffset : 4; UNWIND_CODE UnwindCode[]; } UNWIND_INFO;
typedef struct RUNTIME_FUNCTION { RVA(void()) BeginAddress; RVA EndAddress; RVA(UNWIND_INFO) UnwindInfoAddress; } RUNTIME_FUNCTION;
typedef RUNTIME_FUNCTION IMAGE_RUNTIME_FUNCTION_ENTRY;

// Network headers. Multi-byte numbers are big-endian on the wire.
#pragma pack(push, 1)
enum ETHERTYPE : BE16 { ETHERTYPE_IPV4 = 0x800, ETHERTYPE_ARP = 0x806, ETHERTYPE_WOL = 0x842, ETHERTYPE_VLAN = 0x8100, ETHERTYPE_IPV6 = 0x86DD, ETHERTYPE_MPLS = 0x8847, ETHERTYPE_PPPOE_DISCOVERY = 0x8863, ETHERTYPE_PPPOE_SESSION = 0x8864, ETHERTYPE_EAPOL = 0x888E, ETHERTYPE_LLDP = 0x88CC, ETHERTYPE_PTP = 0x88F7 };
enum IP_PROTOCOL : BYTE { IPPROTO_HOPOPTS = 0, IPPROTO_ICMP = 1, IPPROTO_IGMP = 2, IPPROTO_IPIP = 4, IPPROTO_TCP = 6, IPPROTO_UDP = 17, IPPROTO_IPV6 = 41, IPPROTO_ROUTING = 43, IPPROTO_FRAGMENT = 44, IPPROTO_GRE = 47, IPPROTO_ESP = 50, IPPROTO_AH = 51, IPPROTO_ICMPV6 = 58, IPPROTO_NONE = 59, IPPROTO_OSPF = 89, IPPROTO_SCTP = 132 };
enum __bitmask TCP_FLAGS : BYTE { TH_FIN = 1, TH_SYN = 2, TH_RST = 4, TH_PUSH = 8, TH_ACK = 0x10, TH_URG = 0x20, TH_ECE = 0x40, TH_CWR = 0x80 };
typedef struct ETHERNET_HEADER { MAC_ADDRESS Destination; MAC_ADDRESS Source; ETHERTYPE Type; } ETHERNET_HEADER;
typedef struct VLAN_TAG { BE16 Tag; ETHERTYPE Type; } VLAN_TAG;
typedef struct ARP_HEADER { BE16 HardwareAddressSpace; ETHERTYPE ProtocolAddressSpace; BYTE HardwareAddressLength; BYTE ProtocolAddressLength; BE16 Opcode; MAC_ADDRESS SenderHardware; IPV4_ADDRESS SenderProtocol; MAC_ADDRESS TargetHardware; IPV4_ADDRESS TargetProtocol; } ARP_HEADER;
typedef struct IPV4_HEADER { BYTE HeaderLength : 4; BYTE Version : 4; BYTE TypeOfService; BE16 TotalLength; BE16 Identification; BE16 FlagsAndOffset; BYTE TimeToLive; IP_PROTOCOL Protocol; BE16 HeaderChecksum; IPV4_ADDRESS SourceAddress; IPV4_ADDRESS DestinationAddress; } IPV4_HEADER;
typedef struct IPV6_HEADER { BE32 VersionClassFlow; BE16 PayloadLength; IP_PROTOCOL NextHeader; BYTE HopLimit; IPV6_ADDRESS SourceAddress; IPV6_ADDRESS DestinationAddress; } IPV6_HEADER;
typedef struct TCP_HEADER { BE16 SourcePort; BE16 DestinationPort; BE32 SequenceNumber; BE32 AcknowledgmentNumber; BYTE Reserved : 4; BYTE DataOffset : 4; TCP_FLAGS Flags; BE16 Window; BE16 Checksum; BE16 UrgentPointer; } TCP_HEADER;
typedef struct UDP_HEADER { BE16 SourcePort; BE16 DestinationPort; BE16 Length; BE16 Checksum; } UDP_HEADER;
typedef struct ICMP_HEADER { BYTE Type; BYTE Code; BE16 Checksum; } ICMP_HEADER;
typedef struct DNS_WIRE_HEADER { BE16 Id; BE16 Flags; BE16 QuestionCount; BE16 AnswerCount; BE16 NameServerCount; BE16 AdditionalCount; } DNS_WIRE_HEADER;
#pragma pack(pop)

#pragma pack(push, 1)
typedef struct ICONDIRENTRY { BYTE bWidth; BYTE bHeight; BYTE bColorCount; BYTE bReserved; WORD wPlanes; WORD wBitCount; DWORD dwBytesInRes; FILEOFFSET(BYTE[dwBytesInRes]) dwImageOffset; } ICONDIRENTRY;
typedef struct ICONDIR { WORD idReserved; WORD idType; WORD idCount; ICONDIRENTRY idEntries[]; } ICONDIR;
typedef struct GRPICONDIRENTRY { BYTE bWidth; BYTE bHeight; BYTE bColorCount; BYTE bReserved; WORD wPlanes; WORD wBitCount; DWORD dwBytesInRes; WORD nID; } GRPICONDIRENTRY;
typedef struct GRPICONDIR { WORD idReserved; WORD idType; WORD idCount; GRPICONDIRENTRY idEntries[]; } GRPICONDIR;
#pragma pack(pop)
typedef struct RSAKEYBLOB { struct _PUBLICKEYSTRUC blobheader; struct _RSAPUBKEY rsapubkey; BYTE modulus[]; } RSAKEYBLOB;
