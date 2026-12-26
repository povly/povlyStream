use crate::{
    AnyElement, AnyEntity, App, AppContext, Asset, AssetLogger, Bounds, Element, ElementId, Entity,
    GlobalElementId, ImageAssetLoader, ImageCacheError, InspectorElementId, LayoutId,
    ParentElement, Pixels, RenderImage, Resource, Style, StyleRefinement, Styled, Window, hash,
};

use crate::asset_cache::CachedLoad;
use gpui_util::collections::FxHashMap;
use refineable::Refineable;
use smallvec::SmallVec;
use std::{fmt, sync::Arc};

/// An image cache element, all its child img elements will use the cache specified by this element.
/// Note that this could as simple as passing an `Entity<T: ImageCache>`
pub fn image_cache(image_cache_provider: impl ImageCacheProvider) -> ImageCacheElement {
    ImageCacheElement {
        image_cache_provider: Box::new(image_cache_provider),
        style: StyleRefinement::default(),
        children: SmallVec::default(),
    }
}

/// A dynamically typed image cache, which can be used to store any image cache
#[derive(Clone)]
pub struct AnyImageCache {
    image_cache: AnyEntity,
    load_fn: fn(
        image_cache: &AnyEntity,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>>,
}

impl<I: ImageCache> From<Entity<I>> for AnyImageCache {
    fn from(image_cache: Entity<I>) -> Self {
        Self {
            image_cache: image_cache.into_any(),
            load_fn: any_image_cache::load::<I>,
        }
    }
}

impl AnyImageCache {
    /// Load an image given a resource
    /// returns the result of loading the image if it has finished loading, or None if it is still loading
    pub fn load(
        &self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        (self.load_fn)(&self.image_cache, resource, window, cx)
    }
}

mod any_image_cache {
    use super::*;

    pub(crate) fn load<I: 'static + ImageCache>(
        image_cache: &AnyEntity,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let image_cache = image_cache.clone().downcast::<I>().unwrap();
        image_cache.update(cx, |image_cache, cx| image_cache.load(resource, window, cx))
    }
}

/// An image cache element.
pub struct ImageCacheElement {
    image_cache_provider: Box<dyn ImageCacheProvider>,
    style: StyleRefinement,
    children: SmallVec<[AnyElement; 2]>,
}

impl ParentElement for ImageCacheElement {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements)
    }
}

impl Styled for ImageCacheElement {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Element for ImageCacheElement {
    type RequestLayoutState = SmallVec<[LayoutId; 4]>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let image_cache = self.image_cache_provider.provide(window, cx);
        window.with_image_cache(Some(image_cache), |window| {
            let child_layout_ids = self
                .children
                .iter_mut()
                .map(|child| child.request_layout(window, cx))
                .collect::<SmallVec<_>>();
            let mut style = Style::default();
            style.refine(&self.style);
            let layout_id = window.request_layout(style, child_layout_ids.iter().copied(), cx);
            (layout_id, child_layout_ids)
        })
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        for child in &mut self.children {
            child.prepaint(window, cx);
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let image_cache = self.image_cache_provider.provide(window, cx);
        window.with_image_cache(Some(image_cache), |window| {
            for child in &mut self.children {
                child.paint(window, cx);
            }
        })
    }
}

/// Owns an image load and its cached result.
///
/// Dropping the entry cancels a pending load. Image caches must remove loaded
/// images from windows before discarding the entry.
pub struct ImageCacheItem(CachedLoad<Result<Arc<RenderImage>, ImageCacheError>>);

impl std::fmt::Debug for ImageCacheItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageCacheItem")
            .field("result", &self.get())
            .finish()
    }
}

impl ImageCacheItem {
    /// Starts loading an image into a new cache entry.
    pub fn new(source: &Resource, cx: &mut App) -> Self {
        let future = AssetLogger::<ImageAssetLoader>::load(source.clone(), cx);
        Self(CachedLoad::new(future, cx))
    }

    /// Returns the cached result without subscribing to completion notifications.
    pub fn get(&self) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        self.0.get()
    }

    /// Returns the cached result or subscribes the current view to completion.
    pub fn use_image(&self, window: &Window) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        self.0.use_by(window.current_view())
    }
}

/// An object that can handle the caching and unloading of images.
/// Implementations of this trait should ensure that images are removed from all windows when they are no longer needed.
pub trait ImageCache: 'static {
    /// Load an image given a resource
    /// returns the result of loading the image if it has finished loading, or None if it is still loading
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>>;
}

/// An object that can create an ImageCache during the render phase.
/// See the ImageCache trait for more information.
pub trait ImageCacheProvider: 'static {
    /// Called during the request_layout phase to create an ImageCache.
    fn provide(&mut self, _window: &mut Window, _cx: &mut App) -> AnyImageCache;
}

impl<T: ImageCache> ImageCacheProvider for Entity<T> {
    fn provide(&mut self, _window: &mut Window, _cx: &mut App) -> AnyImageCache {
        self.clone().into()
    }
}

// PATCH(povly-stream): upstream «retain-all» никогда не выгружает
// декодированные изображения — сотни гифок = сотни мегабайт навсегда
// (документация выше обещает LRU, реализации нет). Добавлен expiration
// pool: бюджет на суммарный объём декодированных кадров + LRU-выгрузка
// с освобождением GPU-текстур (подход Chatterino). Вытесненная картинка
// возвращается мгновенно: bytes остаются в дисковом кеше приложения.
/// Дефолт бюджета. Публичный: приложение (povly-stream) берёт его
/// дефолтом настройки `imageCacheMb` (Ф5.3) — источник истины один.
pub const IMAGE_CACHE_BUDGET_BYTES: usize = 96 * 1024 * 1024;
/// Не выгружать то, что использовалось совсем недавно (живые элементы).
const IMAGE_CACHE_MIN_AGE: std::time::Duration = std::time::Duration::from_secs(30);

/// PATCH(povly-stream): рантайм-переопределение бюджета из приложения
/// (настройки чата povly-stream, Ф5.3). `0` — дефолт выше; читается в
/// evict_over_budget без блокировок.
static IMAGE_CACHE_BUDGET_OVERRIDE: std::sync::atomic::AtomicUsize =
	std::sync::atomic::AtomicUsize::new(0);

/// PATCH(povly-stream): задать бюджет декодированных кадров (байты).
/// Приложение вызывает при старте и смене настройки; `0` возвращает
/// дефолт.
pub fn set_image_cache_budget_bytes(bytes: usize) {
	IMAGE_CACHE_BUDGET_OVERRIDE.store(bytes, std::sync::atomic::Ordering::Relaxed);
}

/// PATCH(povly-stream): действующий бюджет — override или дефолт.
fn image_cache_budget_bytes() -> usize {
	match IMAGE_CACHE_BUDGET_OVERRIDE.load(std::sync::atomic::Ordering::Relaxed) {
		0 => IMAGE_CACHE_BUDGET_BYTES,
		bytes => bytes,
	}
}

/// PATCH(povly-stream): объём декодированных кадров картинки (RGBA на кадр).
fn image_bytes(image: &RenderImage) -> usize {
	(0..image.frame_count())
		.map(|i| {
			let size = image.size(i);
			size.width.0 as usize * size.height.0 as usize * 4
		})
		.sum()
}

/// An implementation of ImageCache, that uses an LRU caching strategy to unload images when the cache is full
pub struct RetainAllImageCache {
	items: FxHashMap<u64, ImageCacheItem>,
	/// PATCH(povly-stream): время последнего использования (для LRU).
	last_used: FxHashMap<u64, std::time::Instant>,
	/// PATCH(povly-stream): учтённый объём декодированных кадров по хешам.
	decoded_bytes: FxHashMap<u64, usize>,
	/// PATCH(povly-stream): суммарный объём учтённых кадров.
	total_bytes: usize,
}

impl fmt::Debug for RetainAllImageCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HashMapImageCache")
            .field("num_images", &self.items.len())
            .finish()
    }
}

impl RetainAllImageCache {
    /// Create a new image cache.
    #[inline]
    pub fn new(cx: &mut App) -> Entity<Self> {
        let e = cx.new(|_cx| RetainAllImageCache {
            items: FxHashMap::default(),
            last_used: FxHashMap::default(),
            decoded_bytes: FxHashMap::default(),
            total_bytes: 0,
        });
        cx.observe_release(&e, |image_cache, cx| {
            for (_, item) in std::mem::take(&mut image_cache.items) {
                if let Some(Ok(image)) = item.get() {
                    cx.drop_image(image, None);
                }
            }
        })
        .detach();
        e
    }

    /// Load an image from the given source.
    ///
    /// Returns `None` if the image is loading.
    pub fn load(
        &mut self,
        source: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let hash = hash(source);

        // PATCH(povly-stream): без двойного Borrow — вставка, штамп LRU,
        // учёт объёма декодированных кадров и выгрузка по бюджету.
        if !self.items.contains_key(&hash) {
            self.items.insert(hash, ImageCacheItem::new(source, cx));
        }
        self.last_used.insert(hash, std::time::Instant::now());

        let result = self.items.get(&hash).and_then(|item| item.use_image(window));

        if let Some(Ok(image)) = self.items.get(&hash).and_then(|item| item.get()) {
            if !self.decoded_bytes.contains_key(&hash) {
                let bytes = image_bytes(&image);
                self.decoded_bytes.insert(hash, bytes);
                self.total_bytes += bytes;
            }
        }
        self.evict_over_budget(hash, window, cx);

        result
    }

    /// PATCH(povly-stream): expiration pool — при превышении бюджета
    /// выгружаем самые давно неиспользуемые изображения (старше
    /// `IMAGE_CACHE_MIN_AGE`, кроме текущего), освобождая GPU-текстуры.
    fn evict_over_budget(&mut self, keep_hash: u64, window: &mut Window, cx: &mut App) {
        if self.total_bytes <= image_cache_budget_bytes() {
            return;
        }
        let now = std::time::Instant::now();
        let mut candidates: Vec<(u64, std::time::Instant)> = self
            .last_used
            .iter()
            .map(|(hash, used)| (*hash, *used))
            .filter(|(hash, used)| {
                *hash != keep_hash && now.duration_since(*used) >= IMAGE_CACHE_MIN_AGE
            })
            .collect();
        candidates.sort_by_key(|(_, used)| *used);

        for (hash, _) in candidates {
            if self.total_bytes <= image_cache_budget_bytes() {
                break;
            }
            let Some(bytes) = self.decoded_bytes.get(&hash).copied() else {
                continue;
            };
            if let Some(item) = self.items.remove(&hash)
                && let Some(Ok(image)) = item.get()
            {
                cx.drop_image(image, Some(window));
            }
            self.total_bytes -= bytes;
            self.last_used.remove(&hash);
            self.decoded_bytes.remove(&hash);
            log::debug!(
                "[patch(povly-stream)] image cache eviction: освободено {} байт, осталось {}",
                bytes,
                self.total_bytes
            );
        }
    }

    /// Clear the image cache.
    pub fn clear(&mut self, window: &mut Window, cx: &mut App) {
        for (_, item) in std::mem::take(&mut self.items) {
            if let Some(Ok(image)) = item.get() {
                cx.drop_image(image, Some(window));
            }
        }
        self.last_used.clear();
        self.decoded_bytes.clear();
        self.total_bytes = 0;
    }

    /// Remove the image from the cache by the given source.
    pub fn remove(&mut self, source: &Resource, window: &mut Window, cx: &mut App) {
        let hash = hash(source);
        if let Some(item) = self.items.remove(&hash)
            && let Some(Ok(image)) = item.get()
        {
            cx.drop_image(image, Some(window));
        }
        if let Some(bytes) = self.decoded_bytes.remove(&hash) {
            self.total_bytes -= bytes;
        }
        self.last_used.remove(&hash);
    }

    /// Returns the number of images in the cache.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Returns true if the cache is empty.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

impl ImageCache for RetainAllImageCache {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        RetainAllImageCache::load(self, resource, window, cx)
    }
}

/// Constructs a retain-all image cache that uses the element state associated with the given ID.
pub fn retain_all(id: impl Into<ElementId>) -> RetainAllImageCacheProvider {
    RetainAllImageCacheProvider { id: id.into() }
}

/// A provider struct for creating a retain-all image cache inline
pub struct RetainAllImageCacheProvider {
    id: ElementId,
}

impl ImageCacheProvider for RetainAllImageCacheProvider {
    fn provide(&mut self, window: &mut Window, cx: &mut App) -> AnyImageCache {
        window
            .with_global_id(self.id.clone(), |global_id, window| {
                window.with_element_state::<Entity<RetainAllImageCache>, _>(
                    global_id,
                    |cache, _window| {
                        let cache = cache.unwrap_or_else(|| RetainAllImageCache::new(cx));
                        (cache.clone(), cache)
                    },
                )
            })
            .into()
    }
}
