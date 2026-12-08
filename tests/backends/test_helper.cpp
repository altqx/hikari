#include "hikari/backends/helper_endpoint.h"

#include <algorithm>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <string>
#include <thread>

using namespace hikari::backends::helper;

int main(int argc, char **argv)
{
    std::uint32_t version = 1;
    for (int i = 1; i + 1 < argc; ++i)
        if (std::string(argv[i]) == "--version")
            version = static_cast<std::uint32_t>(std::stoul(argv[i + 1]));
    const bool events = std::find(argv + 1, argv + argc, std::string("--events")) != argv + argc;
    const RequestHandler onEvent = [](const Frame &event, Responder &r) {
        r.reply(bytesOf("event:" + textOf(event.payload)));
        r.terminal(Outcome::Ok);
    };
    return runHelper("test-helper", version, [](const Frame &request, Responder &r) {
        const std::string command = textOf(request.payload);
        if (command.starts_with("echo:")) {
            r.reply(bytesOf(command.substr(5)));
            r.terminal(Outcome::Ok);
        } else if (command == "progress") {
            for (int i = 1; i <= 3; ++i)
                r.progress(bytesOf(std::to_string(i)));
            r.terminal(Outcome::Ok);
        } else if (command == "crash") {
            std::_Exit(42);
        } else if (command == "wait") {
            while (!r.cancelled())
                std::this_thread::sleep_for(std::chrono::milliseconds(5));
            r.terminal(Outcome::Cancelled);
        } else if (command == "duplicate") {
            r.terminal(Outcome::Ok);
            sendUncheckedFrame(Frame{Kind::Terminal, 0, request.session, request.run, request.request, {}});
        } else if (command.starts_with("service:")) {
            const auto answer = r.call(bytesOf(command.substr(8)));
            if (!answer) {
                r.terminal(answer.error());
                return;
            }
            r.reply(*answer);
            r.terminal(Outcome::Ok);
        } else if (command.starts_with("huge-")) {
            std::vector<std::byte> huge(kMaxPayload + 1, std::byte{1});
            if (command == "huge-reply")
                r.reply(std::move(huge));
            else if (command == "huge-call")
                (void)r.call(std::move(huge));
            else
                r.terminal(Outcome::Ok, std::move(huge));
            r.terminal(Outcome::Ok);
        } else if (command == "noisy") {
            std::printf("HKRI junk on stdout\n");
            std::fflush(stdout);
            std::fprintf(stderr, "junk on stderr\n");
            r.terminal(Outcome::Ok);
        } else {
            r.terminal(Outcome::Unsupported);
        }
    }, events ? onEvent : RequestHandler{});
}
