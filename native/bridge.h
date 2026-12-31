#pragma once
// Thin C++ layer over libtorrent. Everything here is called from one thread.

#include "rust/cxx.h"

#include <libtorrent/add_torrent_params.hpp>
#include <libtorrent/session.hpp>
#include <libtorrent/torrent_handle.hpp>

#include <boost/shared_array.hpp>

#include <chrono>
#include <cstdint>
#include <filesystem>
#include <memory>
#include <set>
#include <string>
#include <vector>

namespace nyaa {

struct EngineConfig;
struct TorrentStatus;
struct FileEntry;
struct FileSpan;
struct PieceDone;
struct TorrentInfo;

class Engine {
public:
    Engine(std::filesystem::path state_dir, EngineConfig const& cfg);

    rust::String add_magnet(rust::Str uri, rust::Str save_path, bool paused);
    rust::String add_file(rust::Slice<const std::uint8_t> data, rust::Str save_path, bool paused);
    void pause(rust::Str id);
    void resume(rust::Str id);
    void remove(rust::Str id, bool delete_files);
    void set_file_wanted(rust::Str id, std::int32_t index, bool wanted);
    void apply_config(EngineConfig const& cfg);

    // Fetches just this file, in order, right away.
    void start_stream(rust::Str id, std::int32_t index);
    void discard_file(rust::Str id, std::int32_t index);
    FileSpan file_span(rust::Str id, std::int32_t index) const;
    // Fetch a piece within `ms`. With `read`, it is then listed in pieces().
    void want_piece(rust::Str id, std::int32_t piece, std::int32_t ms, bool read);
    void unwant_piece(rust::Str id, std::int32_t piece);
    rust::Vec<PieceDone> pieces() const;
    rust::Slice<const std::uint8_t> piece_bytes(std::size_t i) const;
    void clear_pieces() { m_pieces.clear(); }

    // Handles libtorrent events. tick() does this too, along with regular upkeep.
    void poll();

    // Handles libtorrent events; returns messages the user should see.
    rust::Vec<rust::String> tick();
    rust::Vec<TorrentStatus> statuses() const;
    // `verified_only` counts just the data that passed its hash check.
    rust::Vec<FileEntry> files(rust::Str id, bool verified_only) const;

    // Writes resume data for every torrent. Call once, before dropping.
    void shutdown();

    std::uint16_t listen_port() const;
    void connect_peer(rust::Str id, rust::Str ip, std::uint16_t port);

private:
    rust::String add(lt::add_torrent_params params, rust::Str save_path, bool paused);
    lt::torrent_handle find(rust::Str id) const;
    std::filesystem::path resume_path(std::string const& id) const;
    void save(lt::torrent_handle const& h, lt::resume_data_flags_t flags);
    void load_saved();
    void write_resume(lt::add_torrent_params const& params, std::string const& id);
    void enforce_ratio();

    struct Piece {
        std::string id;
        int index;
        std::string error;
        boost::shared_array<char> data;
        std::size_t size;
    };
    std::vector<Piece> m_pieces;

    std::filesystem::path m_state_dir;
    // Save requests libtorrent has not answered yet.
    int m_saves = 0;
    // Disk writes to wait for while closing.
    int m_flushes = 0;
    float m_stop_ratio = -1.f;
    int m_failcount = 3;
    // Finished torrents the user started again on purpose: exempt from the ratio rule.
    std::set<std::string> m_keep_seeding;
    rust::Vec<rust::String> m_messages;
    std::chrono::steady_clock::time_point m_last_save;
    // Declared last, so it is destroyed first.
    std::unique_ptr<lt::session> m_session;
};

TorrentInfo read_torrent(rust::Slice<const std::uint8_t> data);

std::unique_ptr<Engine> new_engine(rust::Str state_dir, EngineConfig const& cfg);

} // namespace nyaa
