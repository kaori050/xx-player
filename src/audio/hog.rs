use std::ptr::NonNull;

use anyhow::{Result, ensure};
use coreaudio::audio_unit::macos_helpers::{get_hogging_pid, toggle_hog_mode};
use cpal::traits::DeviceTrait;
use objc2_core_audio::{
    AudioObjectGetPropertyData, AudioObjectPropertyAddress, kAudioHardwarePropertyTranslateUIDToDevice,
    kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject,
};
use objc2_core_foundation::CFString;

pub struct HogMode {
    id: u32,
    owned: bool,
}

impl HogMode {
    pub fn take(device: &cpal::Device) -> Result<Self> {
        let device_id = device.id()?;
        let uid = CFString::from_str(device_id.id());
        let uid_ptr = &*uid as *const CFString;
        let property = AudioObjectPropertyAddress {
            mSelector: kAudioHardwarePropertyTranslateUIDToDevice,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        let mut id = 0_u32;
        let mut size = size_of::<u32>() as u32;
        // HAL reads a CFStringRef qualifier and writes one AudioDeviceID.
        let status = unsafe {
            AudioObjectGetPropertyData(
                kAudioObjectSystemObject as u32,
                NonNull::from(&property),
                size_of::<*const CFString>() as u32,
                (&uid_ptr as *const *const CFString).cast(),
                NonNull::from(&mut size),
                NonNull::from(&mut id).cast(),
            )
        };
        ensure!(
            status == 0 && id != 0,
            "CoreAudio could not resolve the output device ({status})"
        );
        let pid = std::process::id() as i32;
        let owner = get_hogging_pid(id)?;
        ensure!(
            owner == -1 || owner == pid,
            "CoreAudio output is held by another process"
        );
        let owned = owner == -1;
        if owned {
            ensure!(toggle_hog_mode(id)? == pid, "CoreAudio refused exclusive access");
        }
        Ok(Self { id, owned })
    }
}

impl Drop for HogMode {
    fn drop(&mut self) {
        if self.owned && get_hogging_pid(self.id).ok() == Some(std::process::id() as i32) {
            let _ = toggle_hog_mode(self.id);
        }
    }
}
