//! The service manager.
use super::winapi::{check, is, text_at, wide};
use anyhow::{Result, bail};
use std::io;
use std::ptr::{null, null_mut};
use std::time::Duration;
use windows_sys::Win32::Foundation::{
    ERROR_INVALID_SERVICE_CONTROL, ERROR_MORE_DATA, ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_CANNOT_ACCEPT_CTRL, ERROR_SERVICE_DOES_NOT_EXIST,
    ERROR_SERVICE_NOT_ACTIVE,
};
use windows_sys::Win32::System::Services::{
    ChangeServiceConfig2W, ChangeServiceConfigW, CloseServiceHandle, ControlService, CreateServiceW, DeleteService, ENUM_SERVICE_STATUS_PROCESSW,
    EnumServicesStatusExW, OpenSCManagerW, OpenServiceW, QUERY_SERVICE_CONFIGW, QueryServiceConfigW, QueryServiceStatus, QueryServiceStatusEx, SC_ACTION, SC_ACTION_RESTART,
    SC_ENUM_PROCESS_INFO, SC_HANDLE, SC_STATUS_PROCESS_INFO, SERVICE_ALL_ACCESS, SERVICE_AUTO_START, SERVICE_CONFIG_DESCRIPTION, SERVICE_CONFIG_FAILURE_ACTIONS,
    SERVICE_CONTROL_STOP, SERVICE_DEMAND_START, SERVICE_DESCRIPTIONW, SERVICE_ERROR_IGNORE, SERVICE_FAILURE_ACTIONSW, SERVICE_NO_CHANGE, SERVICE_STATE_ALL,
    SERVICE_STATUS, SERVICE_STATUS_PROCESS, SERVICE_STOPPED, SERVICE_WIN32, SERVICE_WIN32_OWN_PROCESS, StartServiceW,
};

/// How a runner service is set up.
pub struct Setup {
    pub display: String,
    pub description: String,
    pub program: String,
    pub at_boot: bool,
    pub account: String,
    pub password: String,
}

/// An open service, or the service manager itself.
struct Opened(SC_HANDLE);

impl Drop for Opened {
    fn drop(&mut self) {
        // SAFETY: opened by a call in this file and closed once.
        unsafe { CloseServiceHandle(self.0) };
    }
}

fn opened(handle: SC_HANDLE) -> io::Result<Opened> {
    if handle.is_null() { Err(io::Error::last_os_error()) } else { Ok(Opened(handle)) }
}

pub struct Manager(Opened);

pub struct Service(Opened);

fn start_type(at_boot: bool) -> u32 {
    if at_boot { SERVICE_AUTO_START } else { SERVICE_DEMAND_START }
}

impl Manager {
    pub fn connect(access: u32) -> io::Result<Manager> {
        // SAFETY: null names mean this computer and its active database.
        opened(unsafe { OpenSCManagerW(null(), null(), access) }).map(Manager)
    }

    /// Opens a service, or none when it does not exist.
    pub fn open(&self, name: &str, access: u32) -> io::Result<Option<Service>> {
        // SAFETY: the manager is open and the name NUL-terminated.
        match opened(unsafe { OpenServiceW(self.0.0, wide(name).as_ptr(), access) }) {
            Ok(service) => Ok(Some(Service(service))),
            Err(e) if is(&e, ERROR_SERVICE_DOES_NOT_EXIST) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Creates the service, or gives an existing one this setup.
    pub fn install(&self, name: &str, setup: &Setup) -> io::Result<Service> {
        let (display, program, account, password) = (wide(&setup.display), wide(&setup.program), wide(&setup.account), wide(&setup.password));
        let (own, start, ignore) = (SERVICE_WIN32_OWN_PROCESS, start_type(setup.at_boot), SERVICE_ERROR_IGNORE);
        let existing = self.open(name, SERVICE_ALL_ACCESS)?;
        // SAFETY: every text is NUL-terminated and outlives the calls.
        let service = unsafe {
            if let Some(service) = existing {
                let handle = service.0.0;
                check(ChangeServiceConfigW(
                    handle, own, start, ignore, program.as_ptr(), null(), null_mut(), null(), account.as_ptr(), password.as_ptr(), display.as_ptr(),
                ))?;
                service
            } else {
                Service(opened(CreateServiceW(
                    self.0.0, wide(name).as_ptr(), display.as_ptr(), SERVICE_ALL_ACCESS, own, start, ignore, program.as_ptr(), null(), null_mut(), null(),
                    account.as_ptr(), password.as_ptr(),
                ))?)
            }
        };
        let mut text = wide(&setup.description);
        let description = SERVICE_DESCRIPTIONW { lpDescription: text.as_mut_ptr() };
        // SAFETY: the structure and its text outlive the call.
        check(unsafe { ChangeServiceConfig2W(service.0.0, SERVICE_CONFIG_DESCRIPTION, (&raw const description).cast()) })?;
        Ok(service)
    }

    /// The names of all services.
    pub fn names(&self) -> io::Result<Vec<String>> {
        let (mut needed, mut count) = (64 << 10, 0);
        loop {
            let mut buffer = vec![0u64; needed as usize / 8 + 1];
            let mut resume = 0;
            let size = size_of_val(&buffer[..]) as u32;
            // SAFETY: the size matches the buffer, whose entries point into it.
            unsafe {
                let list = buffer.as_mut_ptr().cast();
                let result = EnumServicesStatusExW(
                    self.0.0, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, list, size, &mut needed, &mut count, &mut resume, null(),
                );
                match check(result) {
                    Ok(()) => {
                        let entries = std::slice::from_raw_parts(list.cast::<ENUM_SERVICE_STATUS_PROCESSW>(), count as usize);
                        return Ok(entries.iter().map(|e| text_at(e.lpServiceName)).collect());
                    }
                    Err(e) if is(&e, ERROR_MORE_DATA) => needed += size,
                    Err(e) => return Err(e),
                }
            }
        }
    }
}

impl Service {
    /// The account it runs as, and whether it starts with the computer.
    pub fn config(&self) -> io::Result<(String, bool)> {
        let mut buffer = [0u64; 1024]; // 8 KiB is the most Windows asks for
        let mut needed = 0;
        // SAFETY: the size matches the buffer, which the texts lie in.
        unsafe {
            let config = buffer.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
            check(QueryServiceConfigW(self.0.0, config, size_of_val(&buffer) as u32, &mut needed))?;
            Ok((text_at((*config).lpServiceStartName), (*config).dwStartType == SERVICE_AUTO_START))
        }
    }

    fn change(&self, start: u32, account: *const u16, password: *const u16) -> io::Result<()> {
        // SAFETY: the texts are null (no change) or NUL-terminated.
        check(unsafe {
            ChangeServiceConfigW(self.0.0, SERVICE_NO_CHANGE, start, SERVICE_NO_CHANGE, null(), null(), null_mut(), null(), account, password, null())
        })
    }

    pub fn set_password(&self, account: &str, password: &str) -> io::Result<()> {
        self.change(SERVICE_NO_CHANGE, wide(account).as_ptr(), wide(password).as_ptr())
    }

    pub fn set_start(&self, at_boot: bool) -> io::Result<()> {
        self.change(start_type(at_boot), null(), null())
    }

    /// Lets Windows start it again a minute after it fails, twice a day.
    pub fn restart_on_failure(&self) -> io::Result<()> {
        let mut again = [SC_ACTION { Type: SC_ACTION_RESTART, Delay: 60_000 }; 2];
        let actions = SERVICE_FAILURE_ACTIONSW { dwResetPeriod: 86400, cActions: again.len() as u32, lpsaActions: again.as_mut_ptr(), ..Default::default() };
        // SAFETY: the structure and its actions outlive the call.
        check(unsafe { ChangeServiceConfig2W(self.0.0, SERVICE_CONFIG_FAILURE_ACTIONS, (&raw const actions).cast()) })
    }

    pub fn start(&self) -> io::Result<()> {
        // SAFETY: the service is open and gets no arguments.
        match check(unsafe { StartServiceW(self.0.0, 0, null()) }) {
            Err(e) if is(&e, ERROR_SERVICE_ALREADY_RUNNING) => Ok(()),
            other => other,
        }
    }

    pub fn state(&self) -> io::Result<u32> {
        let mut status = SERVICE_STATUS::default();
        // SAFETY: status receives the answer.
        check(unsafe { QueryServiceStatus(self.0.0, &mut status) })?;
        Ok(status.dwCurrentState)
    }

    /// The process it runs in, 0 when stopped.
    pub fn process(&self) -> io::Result<u32> {
        let (mut status, mut needed) = (SERVICE_STATUS_PROCESS::default(), 0);
        // SAFETY: the size is that of status, which receives the answer.
        check(unsafe {
            QueryServiceStatusEx(self.0.0, SC_STATUS_PROCESS_INFO, (&raw mut status).cast(), size_of::<SERVICE_STATUS_PROCESS>() as u32, &mut needed)
        })?;
        Ok(status.dwProcessId)
    }

    /// Stops it and waits. A service that is still starting refuses the stop,
    /// so it is sent again until accepted.
    pub fn stop(&self) -> Result<()> {
        let mut sent = false;
        for _ in 0..120 {
            if self.state()? == SERVICE_STOPPED {
                return Ok(());
            }
            if !sent {
                let mut status = SERVICE_STATUS::default();
                // SAFETY: status receives the answer.
                match check(unsafe { ControlService(self.0.0, SERVICE_CONTROL_STOP, &mut status) }) {
                    Ok(()) => sent = true,
                    Err(e) if is(&e, ERROR_SERVICE_NOT_ACTIVE) => sent = true,
                    Err(e) if is(&e, ERROR_INVALID_SERVICE_CONTROL) || is(&e, ERROR_SERVICE_CANNOT_ACCEPT_CTRL) => {}
                    Err(e) => return Err(e.into()),
                }
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        bail!("the runner service did not stop within 30 seconds")
    }

    pub fn delete(&self) -> io::Result<()> {
        // SAFETY: the service is open.
        check(unsafe { DeleteService(self.0.0) })
    }
}
