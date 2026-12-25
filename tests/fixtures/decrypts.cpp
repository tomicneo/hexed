// Decrypts its last six bytes and runs them. Returns 42, or crashes when one of them was changed.
#pragma section(".stub", read, write, execute)
#pragma comment(linker, "/SECTION:.stub,ERW")

extern "C" __declspec(dllexport) __declspec(allocate(".stub")) unsigned char stub[] = {
    0x48, 0x8D, 0x0D, 0x0F, 0, 0, 0, // lea rcx, [behind the loop]
    0xBA, 6, 0, 0, 0,                // mov edx, 6
    0x80, 0x31, 0x5A,                // xor byte ptr [rcx], 5Ah
    0x48, 0xFF, 0xC1,                // inc rcx
    0xFF, 0xCA,                      // dec edx
    0x75, 0xF6,                      // jne to the xor
    0xE2, 0x70, 0x5A, 0x5A, 0x5A, 0x99, // mov eax, 42; ret
    0xCC, 0xCC,
};

int main() { return ((int (*)())(void *)stub)(); }
