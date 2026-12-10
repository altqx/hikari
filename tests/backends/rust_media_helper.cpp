#include "hikari-ffms2-bridge/src/lib.rs.h"
#include "rust/cxx.h"

#include <cstdio>
#include <cstdlib>
#include <unistd.h>

int main()
{
    std::fflush(stdout);
    const int protocol = ::dup(1);
    ::dup2(2, 1);
    try {
        return hikari::rust::ffms2::media_helper_main(protocol);
    } catch (const ::rust::Error &) {
        std::abort();
    }
}
