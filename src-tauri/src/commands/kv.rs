use crate::error::AppError;
use crate::kv::KvStore;
use tauri::State;

#[tauri::command]
pub fn app_state_get(key: String, kv: State<'_, KvStore>) -> Result<Option<String>, AppError> {
    kv.get(&key)
}

#[tauri::command]
pub fn app_state_set(key: String, value: String, kv: State<'_, KvStore>) -> Result<(), AppError> {
    kv.set(&key, &value)
}
