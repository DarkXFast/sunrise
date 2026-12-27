//! Native worker adapters for API-owned block state provider types: the engine's
//! `ModBlockStateProviderType` and `ModBlockStateProvider` around a mod's
//! `BlockStateProviderType` and `BlockStateProvider`.
use super::api_values::block_state::Index;
use super::native_structure_types::engine_heightmap;
use super::native_worldgen::WorkerResources;
use mod_api::{
    BiomeKey, BlockKey, BlockMetadata, BlockState, BlockStateProvider as ApiBlockStateProvider,
    BlockStateProviderContext, BlockStateProviderDecodeContext, BlockStateProviderRef,
    BlockStateProviderType, FeatureError, HeightmapType, RandomSource,
};
use std::sync::Arc;
use sunrise_mod_runtime::block_definitions::Blocks;
use sunrise_world::registry::{BlockRegistry, BlockStateId};
use sunrise_world::worldgen::state_provider::{
    BlockStateProvider,
    mod_providers::{
        ModBlockStateProvider, ModBlockStateProviderContext, ModBlockStateProviderType,
        ModBlockStateProviderTypes, ProviderDecodeScope,
    },
};

fn provider_ref(provider: Arc<BlockStateProvider>) -> BlockStateProviderRef {
    let mod_provider = provider.as_mod().and_then(|inner| {
        let inner: &dyn std::any::Any = &**inner;
        inner
            .downcast_ref::<ModProvider>()
            .map(|provider| provider.inner.clone())
    });
    mod_api::__private::block_state_provider_ref(provider, mod_provider)
}

fn engine_provider(handle: &BlockStateProviderRef) -> Option<Arc<BlockStateProvider>> {
    mod_api::__private::block_state_provider_payload(handle)
        .clone()
        .downcast::<BlockStateProvider>()
        .ok()
}

/// Decode context over the engine's block state provider codec.
struct Decoding<'a, 'r> {
    scope: &'a ProviderDecodeScope<'a, 'r>,
    registry: &'a BlockRegistry,
    worker: &'a WorkerResources,
}
impl BlockStateProviderDecodeContext for Decoding<'_, '_> {
    fn metadata(&self) -> &dyn BlockMetadata {
        self.worker.metadata
    }
    fn state(&self, block: BlockKey) -> BlockState {
        self.worker.state(block)
    }
    fn state_with(&self, block: BlockKey, properties: &[(&str, &str)]) -> BlockState {
        self.worker.state_with(self.registry, block, properties)
    }
    fn block(&self, id: &str) -> Option<BlockKey> {
        self.worker.metadata.key(id)
    }
    fn provider(
        &self,
        config: &sunrise_core::nbt::Tag,
    ) -> Result<BlockStateProviderRef, FeatureError> {
        let value = sunrise_core::json_nbt::tag_to_json(config)
            .map_err(|e| FeatureError::new(std::io::Error::other(e.to_string())))?;
        let provider = self
            .scope
            .decode_provider(&value.to_string())
            .map_err(|e| FeatureError::new(std::io::Error::other(e.to_string())))?;
        Ok(provider_ref(Arc::new(provider)))
    }
}

/// Provider context over the engine's `ModBlockStateProviderContext`.
struct Evaluating<'a> {
    inner: &'a mut dyn ModBlockStateProviderContext,
    registry: Option<&'static BlockRegistry>,
    worker: Option<&'static WorkerResources>,
    fallback_index: &'a Index,
    fallback_metadata: &'static Blocks,
    fallback_air: BlockState,
}
impl Evaluating<'_> {
    fn index(&self) -> &Index {
        self.worker
            .map_or(self.fallback_index, |worker| &worker.index)
    }
    fn metadata_ref(&self) -> &'static Blocks {
        self.worker
            .map_or(self.fallback_metadata, |worker| worker.metadata)
    }
    fn air(&self) -> BlockState {
        self.worker.map_or(self.fallback_air, |worker| worker.air)
    }
}
impl BlockStateProviderContext for Evaluating<'_> {
    fn metadata(&self) -> &dyn BlockMetadata {
        self.metadata_ref()
    }
    fn state(&self, block: BlockKey) -> BlockState {
        BlockState::of(self.metadata_ref(), block, &[]).unwrap_or_else(|_| self.air())
    }
    fn state_with(&self, block: BlockKey, properties: &[(&str, &str)]) -> BlockState {
        if let (Some(worker), Some(registry)) = (self.worker, self.registry) {
            worker.state_with(registry, block, properties)
        } else {
            let metadata = self.metadata_ref();
            let mut state = BlockState::of(metadata, block, &[]).unwrap_or_else(|_| self.air());
            for &(key, value) in properties {
                if let Ok(next) = state.with(metadata, key, value) {
                    state = next;
                }
            }
            state
        }
    }
    fn is_air(&self, state: BlockState) -> bool {
        if let Some(worker) = self.worker {
            worker.is_air(state)
        } else {
            self.index().to_engine(state).is_ok()
                && matches!(
                    self.metadata_ref().name(state.block()),
                    Ok("minecraft:air" | "minecraft:cave_air" | "minecraft:void_air")
                )
        }
    }
    fn world_seed(&mut self) -> Option<i64> {
        self.inner.world_seed()
    }
    fn min_y(&mut self) -> Option<i32> {
        self.inner.min_y()
    }
    fn max_y(&mut self) -> Option<i32> {
        self.inner.max_y()
    }
    fn sea_level(&mut self) -> Option<i32> {
        self.inner.sea_level()
    }
    fn block(&mut self, pos: [i32; 3]) -> Option<BlockState> {
        self.inner
            .block(pos)
            .and_then(|state| self.index().to_api(state).ok())
    }
    fn block_in_tag(&mut self, pos: [i32; 3], tag: &str) -> Option<bool> {
        self.inner.block_in_tag(pos, tag)
    }
    fn height(&mut self, kind: HeightmapType, x: i32, z: i32) -> Option<i32> {
        self.inner.height(engine_heightmap(kind), x, z)
    }
    fn biome(&mut self, pos: [i32; 3]) -> Option<BiomeKey> {
        self.inner.biome(pos)
    }
    fn apply_provider(
        &mut self,
        provider: &BlockStateProviderRef,
        random: &mut dyn RandomSource,
        pos: [i32; 3],
    ) -> Result<Option<BlockState>, FeatureError> {
        let provider = engine_provider(provider).ok_or_else(|| {
            FeatureError::new(std::io::Error::other("invalid block state provider handle"))
        })?;
        let state = self
            .inner
            .apply_provider(&provider, random, pos)
            .map_err(|e| FeatureError::new(std::io::Error::other(e)))?;
        Ok(state.and_then(|state| self.index().to_api(state).ok()))
    }
}

/// The engine's block state provider type around a mod's.
struct ProviderType {
    inner: Arc<dyn BlockStateProviderType>,
}
impl ModBlockStateProviderType for ProviderType {
    fn decode(
        &self,
        config: &serde_json::Value,
        scope: &ProviderDecodeScope<'_, '_>,
    ) -> Result<Arc<dyn ModBlockStateProvider>, String> {
        let registry = scope.block_registry();
        let worker = WorkerResources::get(registry).map_err(|e| e.to_string())?;
        let config = sunrise_core::json_nbt::json_to_tag(config).map_err(|e| e.to_string())?;
        let context = Decoding {
            scope,
            registry,
            worker,
        };
        let inner = self
            .inner
            .decode(&context, &config)
            .map_err(|e| e.to_string())?;
        Ok(Arc::new(ModProvider {
            inner,
            index: worker.index.clone(),
            metadata: worker.metadata,
            air: worker.air,
        }))
    }
}

/// The engine's block state provider around a mod's.
struct ModProvider {
    inner: Arc<dyn ApiBlockStateProvider>,
    index: Arc<Index>,
    metadata: &'static Blocks,
    air: BlockState,
}
impl std::fmt::Debug for ModProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModProvider")
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}
impl ModBlockStateProvider for ModProvider {
    fn get_state(
        &self,
        context: &mut dyn ModBlockStateProviderContext,
        random: &mut dyn RandomSource,
        pos: [i32; 3],
    ) -> Result<Option<BlockStateId>, String> {
        let registry = context.block_registry();
        let worker = registry.and_then(|registry| WorkerResources::get(registry).ok());
        let mut evaluating = Evaluating {
            inner: context,
            registry,
            worker,
            fallback_index: &self.index,
            fallback_metadata: self.metadata,
            fallback_air: self.air,
        };
        let state = self
            .inner
            .get_state(&mut evaluating, random, pos)
            .map_err(|e| e.to_string())?;
        match state {
            Some(state) => self
                .index
                .to_engine(state)
                .map(Some)
                .map_err(|e| format!("{e:?}")),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
#[path = "native_block_state_providers/tests.rs"]
mod tests;

/// Registered API declarations become engine adapters once.
pub fn installed_block_state_provider_types() -> ModBlockStateProviderTypes {
    mod_api::__private::block_state_provider_type_declarations()
        .into_iter()
        .map(|(id, inner)| {
            let ty: Arc<dyn ModBlockStateProviderType> = Arc::new(ProviderType { inner });
            (id, ty)
        })
        .collect()
}
