//! AIのモデルを載せるときに、空けておくグラフィックメモリの量を決める。
//!
//! llama.cppは、ほかのアプリの使用量を考えずに載せる。載せすぎると、Windowsがメモリの
//! 入れ替えを続け、全部のアプリの画面が固まる（`docs/decisions/0015-ai-chat.md`）。

use windows::{
    Win32::{
        Graphics::Dxgi::{
            CreateDXGIFactory1, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO,
            IDXGIAdapter3, IDXGIFactory1,
        },
        System::Performance::{
            PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_LARGE, PDH_HCOUNTER, PDH_HQUERY,
            PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
            PdhGetFormattedCounterArrayW, PdhOpenQueryW,
        },
    },
    core::{Interface, PCWSTR, w},
};

/// ほかのアプリがこれから使う分（MiB）。
const SPARE: u64 = 512;
/// これ以上の大きさなら、半分までしか使わない（MiB）。小さいGPUで半分にすると、遅くなりすぎる。
const LARGE: u64 = 15_000;

/// 空けておく量（MiB）。調べられなければ `None`。
pub fn margin() -> Option<u64> {
    let (size, budget) = size()?;
    Some(leave(size, budget, used().unwrap_or(0)))
}

/// `budget` は、Windowsが1つのアプリに許す量。llama.cppは、これを空きとみなす。
fn leave(size: u64, budget: u64, used: u64) -> u64 {
    let half = if size >= LARGE {
        budget.saturating_sub(size / 2)
    } else {
        0
    };
    half.max(used + SPARE)
}

/// 一番大きいGPUの、メモリの大きさと、Windowsが1つのアプリに許す量（MiB）。
fn size() -> Option<(u64, u64)> {
    // SAFETY: 渡すのは、呼び出しの間だけ使う手元の変数だけ
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let adapters = (0..).map_while(|i| factory.EnumAdapters1(i).ok());
        let sizes = adapters.filter_map(|a| {
            let size = a.GetDesc1().ok()?.DedicatedVideoMemory as u64;
            let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            let a: IDXGIAdapter3 = a.cast().ok()?;
            a.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info)
                .ok()?;
            Some((size >> 20, info.Budget >> 20))
        });
        sizes.max()
    }
}

/// 一番多く使われているGPUの、全部のアプリの使用量の合計（MiB）。
fn used() -> Option<u64> {
    let mut query = PDH_HQUERY::default();
    // SAFETY: `query` は開いた後に1回だけ閉じ、閉じた後は使わない
    unsafe {
        if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 {
            return None;
        }
        let list = read(query);
        PdhCloseQuery(query);
        total(list?)
    }
}

/// アプリごとの使用量（バイト）。
///
/// # Safety
/// `query` は開いていること。
unsafe fn read(query: PDH_HQUERY) -> Option<Vec<(String, i64)>> {
    type Item = PDH_FMT_COUNTERVALUE_ITEM_W;
    let mut counter = PDH_HCOUNTER::default();
    let (mut bytes, mut count) = (0, 0);
    // SAFETY: 1回目の呼び出しで必要な大きさを聞き、その分を確保してから渡す。
    // 名前は同じ領域の中を指すので、領域を捨てる前に写す
    unsafe {
        let path = w!("\\GPU Process Memory(*)\\Dedicated Usage");
        if PdhAddEnglishCounterW(query, path, 0, &mut counter) != 0
            || PdhCollectQueryData(query) != 0
        {
            return None;
        }
        PdhGetFormattedCounterArrayW(counter, PDH_FMT_LARGE, &mut bytes, &mut count, None);
        let mut items = vec![Item::default(); (bytes as usize).div_ceil(size_of::<Item>())];
        let buffer = Some(items.as_mut_ptr());
        if PdhGetFormattedCounterArrayW(counter, PDH_FMT_LARGE, &mut bytes, &mut count, buffer) != 0
        {
            return None;
        }
        let items = items.iter().take(count as usize);
        let valid = items.filter(|i| i.FmtValue.CStatus <= 1 && !i.szName.is_null());
        let pair = |i: &Item| Some((i.szName.to_string().ok()?, i.FmtValue.Anonymous.largeValue));
        Some(valid.filter_map(pair).collect())
    }
}

/// 名前は `pid_<番号>_luid_<GPUの番号>_phys_<番号>` の形。
fn total(list: Vec<(String, i64)>) -> Option<u64> {
    let mut gpus = std::collections::HashMap::<String, u64>::new();
    for (name, bytes) in list {
        let gpu = name.split_once("_luid_")?.1.to_owned();
        *gpus.entry(gpu).or_default() += bytes.max(0) as u64;
    }
    gpus.into_values().max().map(|bytes| bytes >> 20)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_each_gpu() {
        let item = |name: &str, mib: i64| (name.to_owned(), mib << 20);
        let list = vec![
            item("pid_1_luid_0x0_0xA_phys_0", 300),
            item("pid_2_luid_0x0_0xA_phys_0", 500),
            item("pid_1_luid_0x0_0xB_phys_0", 700),
        ];
        assert_eq!(total(list), Some(800));
        assert_eq!(total(vec![]), None);
    }

    #[test]
    fn leaves_memory_for_other_apps() {
        // 16 GBでは半分まで。ほかのアプリが多く使っていれば、もっと空ける
        assert_eq!(leave(16_000, 15_000, 2_000), 7_000);
        assert_eq!(leave(16_000, 15_000, 9_000), 9_512);
        assert_eq!(leave(8_000, 7_300, 1_000), 1_512);
    }

    /// GPUのないPCでも、失敗せずに終わる。
    #[test]
    fn reads_this_computer() {
        println!("{:?} {:?} {:?}", size(), used(), margin());
    }
}
