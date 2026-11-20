//! Product instance of the shared classic AIO context-admission budget.

use tk_linux_aio::event_budget::EventBudget;

pub(crate) static CLASSIC_AIO_BUDGET: EventBudget = EventBudget::new(0x10000);
