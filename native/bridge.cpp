#include "bridge.h"
#include "anicookie/src/engine.rs.h"

#include <libtorrent/alert_types.hpp>
#include <libtorrent/hex.hpp>
#include <libtorrent/load_torrent.hpp>
#include <libtorrent/magnet_uri.hpp>
#include <libtorrent/read_resume_data.hpp>
#include <libtorrent/session_params.hpp>
#include <libtorrent/settings_pack.hpp>
#include <libtorrent/torrent_info.hpp>
#include <libtorrent/torrent_status.hpp>
#include <libtorrent/write_resume_data.hpp>

#include <algorithm>
#include <fstream>
#include <thread>
#include <iterator>
#include <stdexcept>
#include <vector>

namespace nyaa {
namespace {

namespace fs = std::filesystem;
using clock = std::chrono::steady_clock;

std::string str(rust::Str s) { return std::string(s.data(), s.size()); }

// Names inside torrents are not always valid UTF-8; the plain constructor would throw.
rust::String lossy(std::string const& s) { return rust::String::lossy(s); }

// Nyaa lists v1 hashes, so prefer those. Unlike get_best(), this does not change
// when a magnet link turns out to be a hybrid torrent.
std::string id_of(lt::info_hash_t const& h) {
    return lt::aux::to_hex(h.has_v1() ? h.v1 : h.get_best());
}

float ratio_of(lt::torrent_status const& s) {
    return s.total_wanted_done > 0
        ? static_cast<float>(static_cast<double>(s.all_time_upload) / static_cast<double>(s.total_wanted_done))
        : 0.f;
}

bool is_complete(lt::torrent_status const& s) {
    return s.state == lt::torrent_status::finished || s.state == lt::torrent_status::seeding;
}

lt::add_torrent_params parse(rust::Slice<const std::uint8_t> data) {
    lt::error_code ec;
    auto params = lt::load_torrent_buffer(
        {reinterpret_cast<char const*>(data.data()), static_cast<std::ptrdiff_t>(data.size())}, ec, {});
    if (ec) throw std::runtime_error("Not a valid torrent file: " + ec.message());
    return params;
}

lt::settings_pack make_settings(EngineConfig const& cfg) {
    lt::settings_pack p;
    p.set_int(lt::settings_pack::alert_mask,
        lt::alert_category::error | lt::alert_category::storage | lt::alert_category::status);
    p.set_str(lt::settings_pack::listen_interfaces, std::string(cfg.listen));
    p.set_int(lt::settings_pack::download_rate_limit, cfg.download_limit);
    p.set_int(lt::settings_pack::upload_rate_limit, cfg.upload_limit);
    p.set_int(lt::settings_pack::active_downloads, cfg.active_downloads);
    p.set_int(lt::settings_pack::active_seeds, -1);
    p.set_int(lt::settings_pack::active_limit, -1);
    p.set_bool(lt::settings_pack::enable_dht, cfg.discovery);
    p.set_bool(lt::settings_pack::enable_lsd, cfg.discovery);
    p.set_bool(lt::settings_pack::enable_upnp, cfg.port_forwarding);
    p.set_bool(lt::settings_pack::enable_natpmp, cfg.port_forwarding);
    p.set_int(lt::settings_pack::stop_tracker_timeout, 2);
    // The default of 60 would stall the next episode when only a few people share it.
    p.set_int(lt::settings_pack::min_reconnect_time, 10);
    return p;
}

} // namespace

Engine::Engine(fs::path state_dir, EngineConfig const& cfg)
    : m_state_dir(std::move(state_dir))
    , m_stop_ratio(cfg.stop_ratio)
    , m_last_save(clock::now())
{
    fs::create_directories(m_state_dir);
    m_session = std::make_unique<lt::session>(lt::session_params(make_settings(cfg)));
    load_saved();
}

void Engine::save(lt::torrent_handle const& h, lt::resume_data_flags_t flags) {
    h.save_resume_data(flags);
    ++m_saves;
}

fs::path Engine::resume_path(std::string const& id) const {
    return m_state_dir / (id + ".resume");
}

void Engine::load_saved() {
    for (auto const& entry : fs::directory_iterator(m_state_dir)) {
        if (entry.path().extension() != ".resume") continue;
        std::ifstream in(entry.path(), std::ios::binary);
        std::vector<char> const buf((std::istreambuf_iterator<char>(in)), std::istreambuf_iterator<char>());
        lt::error_code ec;
        auto params = lt::read_resume_data(buf, ec);
        if (!ec) m_session->add_torrent(std::move(params), ec);
        if (ec) m_messages.push_back(lossy(
            "Could not restore " + entry.path().filename().string() + ": " + ec.message()));
    }
}

void Engine::write_resume(lt::add_torrent_params const& params, std::string const& id) {
    auto const buf = lt::write_resume_data_buf(params);
    auto const target = resume_path(id);
    auto tmp = target;
    tmp += ".tmp";
    std::ofstream out(tmp, std::ios::binary | std::ios::trunc);
    out.write(buf.data(), static_cast<std::streamsize>(buf.size()));
    out.close();
    std::error_code ec;
    // Rename over the old file, so a crash never leaves a half-written one.
    if (out) fs::rename(tmp, target, ec);
    if (!out || ec) m_messages.push_back(lossy("Could not save progress for " + params.name));
}

lt::torrent_handle Engine::find(rust::Str id) const {
    auto const wanted = str(id);
    for (auto const& h : m_session->get_torrents())
        if (id_of(h.info_hashes()) == wanted) return h;
    throw std::runtime_error("That torrent is no longer in the list");
}

rust::String Engine::add(lt::add_torrent_params params, rust::Str save_path, bool paused) {
    params.save_path = str(save_path);
    params.flags |= lt::torrent_flags::duplicate_is_error;
    if (paused) {
        params.flags |= lt::torrent_flags::paused;
        params.flags &= ~lt::torrent_flags::auto_managed;
    }
    lt::error_code ec;
    auto const h = m_session->add_torrent(std::move(params), ec);
    if (ec == lt::errors::duplicate_torrent) throw std::runtime_error("Already in your downloads");
    if (ec) throw std::runtime_error(ec.message());
    save(h, lt::torrent_handle::save_info_dict);
    return lossy(id_of(h.info_hashes()));
}

rust::String Engine::add_magnet(rust::Str uri, rust::Str save_path, bool paused) {
    lt::error_code ec;
    auto params = lt::parse_magnet_uri(str(uri), ec);
    if (ec) throw std::runtime_error("Not a valid magnet link: " + ec.message());
    return add(std::move(params), save_path, paused);
}

rust::String Engine::add_file(rust::Slice<const std::uint8_t> data, rust::Str save_path, bool paused) {
    return add(parse(data), save_path, paused);
}

void Engine::pause(rust::Str id) {
    auto const h = find(id);
    m_keep_seeding.erase(str(id));
    h.unset_flags(lt::torrent_flags::auto_managed);
    h.pause(lt::torrent_handle::graceful_pause);
    save(h, lt::torrent_handle::save_info_dict);
}

void Engine::resume(rust::Str id) {
    auto const h = find(id);
    if (is_complete(h.status())) m_keep_seeding.insert(str(id));
    h.clear_error();
    h.set_flags(lt::torrent_flags::auto_managed);
    h.resume();
    save(h, lt::torrent_handle::save_info_dict);
}

void Engine::remove(rust::Str id, bool delete_files) {
    auto const h = find(id);
    m_session->remove_torrent(h, delete_files ? lt::session::delete_files : lt::remove_flags_t{});
    m_keep_seeding.erase(str(id));
    std::error_code ec;
    fs::remove(resume_path(str(id)), ec);
}

void Engine::set_file_wanted(rust::Str id, std::int32_t index, bool wanted) {
    auto const h = find(id);
    h.file_priority(lt::file_index_t{index}, wanted ? lt::default_priority : lt::dont_download);
    save(h, lt::torrent_handle::save_info_dict);
}

void Engine::start_stream(rust::Str id, std::int32_t index) {
    auto const h = find(id);
    auto const info = h.torrent_file();
    if (!info || index < 0 || index >= info->layout().num_files())
        throw std::runtime_error("That video is not in the torrent");
    std::vector<lt::download_priority_t> wanted(
        static_cast<std::size_t>(info->layout().num_files()), lt::dont_download);
    wanted[static_cast<std::size_t>(index)] = lt::default_priority;
    h.prioritize_files(wanted);
    m_keep_seeding.insert(str(id));
    h.clear_error();
    // Not auto-managed, so it never waits in the download queue.
    h.unset_flags(lt::torrent_flags::auto_managed);
    h.set_flags(lt::torrent_flags::sequential_download);
    h.resume();
    save(h, lt::torrent_handle::save_info_dict);
}

void Engine::discard_file(rust::Str id, std::int32_t index) {
    auto const h = find(id);
    auto const info = h.torrent_file();
    if (!info || index < 0 || index >= info->layout().num_files())
        throw std::runtime_error("That video is not in the torrent");
    auto const s = h.status(lt::torrent_handle::query_save_path);
    lt::add_torrent_params params;
    params.ti = info;
    params.added_time = s.added_time;
    params.total_uploaded = s.all_time_upload; // for the ratio
    params.total_downloaded = s.all_time_download;
    params.file_priorities = h.get_file_priorities();
    params.file_priorities.resize(static_cast<std::size_t>(info->layout().num_files()), lt::default_priority);
    params.file_priorities[static_cast<std::size_t>(index)] = lt::dont_download;

    // libtorrent cannot forget part of a torrent. Take it out, delete the file and put it back;
    // the files that remain are checked when the torrent is next started.
    m_session->remove_torrent(h);
    m_keep_seeding.erase(str(id));
    auto const file = fs::u8path(info->layout().file_path(lt::file_index_t{index}, s.save_path));
    std::error_code ec;
    for (auto const deadline = clock::now() + std::chrono::seconds(3);;) {
        fs::remove(file, ec);
        if (!ec || clock::now() > deadline) break; // it stays locked until libtorrent lets go
        std::this_thread::sleep_for(std::chrono::milliseconds(20));
    }
    add(std::move(params), s.save_path, true);
    if (ec) throw std::runtime_error("Could not delete the watched video: " + ec.message());
}

FileSpan Engine::file_span(rust::Str id, std::int32_t index) const {
    auto const info = find(id).torrent_file();
    if (!info || index < 0 || index >= info->layout().num_files())
        throw std::runtime_error("That video is not in the torrent");
    auto const& layout = info->layout();
    FileSpan s;
    s.offset = layout.file_offset(lt::file_index_t{index});
    s.size = layout.file_size(lt::file_index_t{index});
    s.piece_length = layout.piece_length();
    return s;
}

void Engine::want_piece(rust::Str id, std::int32_t piece, std::int32_t ms, bool read) {
    find(id).set_piece_deadline(lt::piece_index_t{piece}, ms,
        read ? lt::torrent_handle::alert_when_available : lt::deadline_flags_t{});
}

void Engine::unwant_piece(rust::Str id, std::int32_t piece) {
    find(id).reset_piece_deadline(lt::piece_index_t{piece});
}

rust::Vec<PieceDone> Engine::pieces() const {
    rust::Vec<PieceDone> out;
    for (auto const& p : m_pieces) {
        PieceDone d;
        d.id = lossy(p.id);
        d.piece = p.index;
        d.error = lossy(p.error);
        out.push_back(std::move(d));
    }
    return out;
}

rust::Slice<const std::uint8_t> Engine::piece_bytes(std::size_t i) const {
    auto const& p = m_pieces.at(i);
    return {reinterpret_cast<std::uint8_t const*>(p.data.get()), p.size};
}

TorrentInfo read_torrent(rust::Slice<const std::uint8_t> data) {
    auto const params = parse(data);
    auto const& layout = params.ti->layout();
    TorrentInfo out;
    out.id = lossy(id_of(params.ti->info_hashes()));
    out.name = lossy(params.ti->name());
    for (auto const i : layout.file_range()) {
        if (layout.pad_file_at(i)) continue;
        FileEntry f;
        f.index = static_cast<int>(i);
        f.path = lossy(layout.file_path(i));
        f.size = layout.file_size(i);
        f.done = 0;
        f.wanted = true;
        out.files.push_back(std::move(f));
    }
    return out;
}

void Engine::apply_config(EngineConfig const& cfg) {
    m_stop_ratio = cfg.stop_ratio;
    m_session->apply_settings(make_settings(cfg));
}

void Engine::enforce_ratio() {
    if (m_stop_ratio < 0.f) return;
    for (auto const& h : m_session->get_torrents()) {
        auto const s = h.status();
        // A torrent with every file unticked also counts as finished; leave it alone.
        if (!is_complete(s) || s.total_wanted <= 0 || (s.flags & lt::torrent_flags::paused)) continue;
        if (ratio_of(s) < m_stop_ratio || m_keep_seeding.count(id_of(s.info_hashes))) continue;
        h.unset_flags(lt::torrent_flags::auto_managed);
        h.pause(lt::torrent_handle::graceful_pause);
        save(h, lt::torrent_handle::save_info_dict);
    }
}

void Engine::poll() {
    std::vector<lt::alert*> alerts;
    m_session->pop_alerts(&alerts);
    for (auto* a : alerts) {
        if (auto const* rd = lt::alert_cast<lt::save_resume_data_alert>(a)) {
            --m_saves;
            // Skip data that arrives after the torrent was removed.
            auto const id = id_of(rd->params.info_hashes);
            auto const all = m_session->get_torrents();
            if (std::any_of(all.begin(), all.end(), [&](auto const& h) { return id_of(h.info_hashes()) == id; }))
                write_resume(rd->params, id);
        } else if (lt::alert_cast<lt::save_resume_data_failed_alert>(a)) {
            --m_saves;
        } else if (lt::alert_cast<lt::cache_flushed_alert>(a)) {
            --m_flushes;
        } else if (auto const* rp = lt::alert_cast<lt::read_piece_alert>(a)) {
            m_pieces.push_back({id_of(rp->handle.info_hashes()), static_cast<int>(rp->piece),
                rp->error ? rp->error.message() : std::string(), rp->buffer,
                rp->error ? 0 : static_cast<std::size_t>(rp->size)});
        } else if (auto const* md = lt::alert_cast<lt::metadata_received_alert>(a)) {
            save(md->handle, lt::torrent_handle::save_info_dict);
        } else if (auto const* fin = lt::alert_cast<lt::torrent_finished_alert>(a)) {
            save(fin->handle, lt::torrent_handle::save_info_dict);
        } else if (auto const* fp = lt::alert_cast<lt::file_prio_alert>(a)) {
            // Once a torrent finishes, libtorrent 2.1.3 stops counting seeds as worth connecting to,
            // and does not count again when another file is wanted, so it would wait forever.
            // Changing this setting makes it count, and the next line makes it act on that.
            m_failcount = m_failcount == 3 ? 4 : 3;
            lt::settings_pack p;
            p.set_int(lt::settings_pack::max_failcount, m_failcount);
            m_session->apply_settings(std::move(p));
            if (fp->handle.is_valid()) fp->handle.set_max_connections(100000 + m_failcount); // no limit of its own
        } else if (auto const* del = lt::alert_cast<lt::torrent_delete_failed_alert>(a);
            del && del->error == boost::system::errc::directory_not_empty) {
            // Its files are gone. The folder stays, because something else is in it.
        } else if (lt::alert_cast<lt::torrent_error_alert>(a)
            || lt::alert_cast<lt::file_error_alert>(a)
            || lt::alert_cast<lt::torrent_delete_failed_alert>(a)
            || lt::alert_cast<lt::listen_failed_alert>(a)) {
            m_messages.push_back(lossy(a->message()));
        }
    }
}

rust::Vec<rust::String> Engine::tick() {
    poll();
    enforce_ratio();

    if (clock::now() - m_last_save > std::chrono::seconds(60)) {
        m_last_save = clock::now();
        for (auto const& h : m_session->get_torrents())
            save(h, lt::torrent_handle::save_info_dict | lt::torrent_handle::only_if_modified);
    }

    rust::Vec<rust::String> out;
    std::swap(out, m_messages);
    return out;
}

rust::Vec<TorrentStatus> Engine::statuses() const {
    rust::Vec<TorrentStatus> out;
    for (auto const& h : m_session->get_torrents()) {
        if (!h.is_valid()) continue;
        auto const s = h.status(lt::torrent_handle::query_name | lt::torrent_handle::query_save_path);
        TorrentStatus t;
        t.id = lossy(id_of(s.info_hashes));
        t.name = lossy(s.name.empty() ? id_of(s.info_hashes) : s.name);
        t.save_path = lossy(s.save_path);
        if (s.errc) t.error = lossy(s.errc.message());

        bool const paused = bool(s.flags & lt::torrent_flags::paused);
        bool const managed = bool(s.flags & lt::torrent_flags::auto_managed);
        if (s.errc) t.state = State::Error;
        else if (s.state == lt::torrent_status::checking_files
            || s.state == lt::torrent_status::checking_resume_data) t.state = State::Checking;
        else if (is_complete(s)) t.state = paused ? State::Finished : State::Seeding;
        else if (paused) t.state = managed ? State::Queued : State::Paused;
        else if (!s.has_metadata) t.state = State::FetchingInfo;
        else t.state = State::Downloading;

        t.progress = s.progress;
        t.wanted = s.total_wanted;
        t.done = s.total_wanted_done;
        t.uploaded = s.all_time_upload;
        t.ratio = ratio_of(s);
        t.down_rate = s.download_payload_rate;
        t.up_rate = s.upload_payload_rate;
        t.peers = s.num_peers;
        t.seeds = s.num_seeds;
        t.added = static_cast<std::int64_t>(s.added_time);
        out.push_back(std::move(t));
    }
    return out;
}

rust::Vec<FileEntry> Engine::files(rust::Str id, bool verified_only) const {
    rust::Vec<FileEntry> out;
    auto const h = find(id);
    auto const info = h.torrent_file();
    if (!info) return out;
    auto const& layout = info->layout();
    auto const progress = h.file_progress(
        verified_only ? lt::torrent_handle::piece_granularity : lt::file_progress_flags_t{});
    auto const priorities = h.get_file_priorities();
    for (auto const i : layout.file_range()) {
        if (layout.pad_file_at(i)) continue;
        auto const n = static_cast<std::size_t>(static_cast<int>(i));
        FileEntry f;
        f.index = static_cast<int>(i);
        f.path = lossy(layout.file_path(i));
        f.size = layout.file_size(i);
        f.done = n < progress.size() ? progress[n] : 0;
        f.wanted = n >= priorities.size() || priorities[n] != lt::dont_download;
        out.push_back(std::move(f));
    }
    return out;
}

void Engine::shutdown() {
    auto const deadline = clock::now() + std::chrono::seconds(20);
    auto const wait_for = [&](int const& left) {
        while (left > 0 && clock::now() < deadline) {
            m_session->wait_for_alert(std::chrono::milliseconds(250));
            poll();
        }
    };
    poll();

    // libtorrent only records pieces that are on disk, so finish writing before saving.
    m_flushes = 0;
    for (auto const& h : m_session->get_torrents()) {
        // A magnet link without its details yet has no files, and would never answer.
        if (!h.torrent_file()) continue;
        h.flush_cache();
        ++m_flushes;
    }
    wait_for(m_flushes);

    m_session->pause();
    for (auto const& h : m_session->get_torrents()) save(h, lt::torrent_handle::save_info_dict);
    // Every request gets one answer, in order. Wait for all of them, including those made
    // earlier: stopping at an older answer would lose the latest progress.
    wait_for(m_saves);
}

std::uint16_t Engine::listen_port() const { return m_session->listen_port(); }

void Engine::connect_peer(rust::Str id, rust::Str ip, std::uint16_t port) {
    find(id).connect_peer({lt::make_address(str(ip)), port});
}

std::unique_ptr<Engine> new_engine(rust::Str state_dir, EngineConfig const& cfg) {
    return std::make_unique<Engine>(fs::u8path(str(state_dir)), cfg);
}

} // namespace nyaa
