/* nn::ro, modules a game loads as it runs: it starts, and has nothing to do. Every module of a game is lifted at its build and its
   pages stay as they are, so what the loader would make read-only after its relocations (ProtectRelro) stays writable. */
#include "hos.h"

HLE(_ZN2nn2ro10InitializeEv) { RET(0); }
HLE(_ZN2nn2ro8FinalizeEv) { RET(0); }
HLE(_ZN2nn2ro12ProtectRelroEPKvS2_S2_S2_S2_) { (void)c; }
