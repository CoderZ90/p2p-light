#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // File transfers share async I/O workers; a worker per logical CPU is unnecessary.
    let workers = std::thread::available_parallelism().map_or(1, |count| count.get().min(4));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .enable_all()
        .build()
        .expect("Airpeer async runtime failed");
    tauri::async_runtime::set(runtime.handle().clone());
    airmesh_lib::run();
}
