// The only C++ in the project.
//
// obs-browser exposes its embedded browser to docks through a small abstract C++ interface
// (`QCef`, declared in obs-browser's panel/browser-panel.hpp). Rust cannot call C++ virtual
// functions or build a std::string, so this file re-declares that interface and forwards a few
// calls. It includes no Qt and no OBS headers: the compiler lays out the vtable from the
// identical declaration, and only the platform's C++ ABI and std::string layout must match the
// ones obs-browser was built with (MSVC STL without iterator debugging, libc++ on macOS,
// libstdc++ with the C++11 ABI on Linux).
#include <string>

#if defined(_MSC_VER)
// obs-browser is a release build: std::string must have the release layout.
static_assert(_ITERATOR_DEBUG_LEVEL == 0, "build with _ITERATOR_DEBUG_LEVEL=0");
static_assert(sizeof(std::string) == 32, "unexpected std::string layout");
#endif
static_assert(sizeof(void *) == 8, "64-bit only");

class QWidget;
class QObject;
class QCefWidget;
struct QCefCookieManager;
template<typename T> class BPtr;

// Every virtual function, in declaration order (browser panel interface version 3). Only the
// order and the signatures matter; the ones after create_cookie_manager are never called.
struct QCef {
	virtual ~QCef() {}
	virtual bool init_browser(void) = 0;
	virtual bool initialized(void) = 0;
	virtual bool wait_for_browser_init(void) = 0;
	virtual QCefWidget *create_widget(QWidget *parent, const std::string &url,
					  QCefCookieManager *cookie_manager = nullptr) = 0;
	virtual QCefCookieManager *create_cookie_manager(const std::string &storage_path,
							 bool persist_session_cookies = false) = 0;
	virtual BPtr<char> get_cookie_path(const std::string &storage_path) = 0;
	virtual void add_popup_whitelist_url(const std::string &url, QObject *obj) = 0;
	virtual void add_force_popup_url(const std::string &url, QObject *obj) = 0;
};

extern "C" {

// Starts the browser engine, on a thread of its own where the system allows that, unless it runs.
void sc_qcef_start(void *qcef) noexcept
{
	try {
		if (qcef)
			static_cast<QCef *>(qcef)->init_browser();
	} catch (...) {
	}
}

// Whether the browser engine runs, so that a widget can make its browser at once.
bool sc_qcef_started(void *qcef) noexcept
{
	try {
		return qcef && static_cast<QCef *>(qcef)->initialized();
	} catch (...) {
		return false;
	}
}

// Returns a new QCefWidget* (a QWidget*) showing `url`, without a parent, or null. UI thread.
// The widget makes its browser the first time it is shown.
void *sc_qcef_create_widget(void *qcef, const char *url) noexcept
{
	QCef *cef = static_cast<QCef *>(qcef);
	if (!cef || !url)
		return nullptr;
	try {
		return cef->create_widget(nullptr, std::string(url), nullptr);
	} catch (...) {
		return nullptr;
	}
}

// Deletes a QCef object through its virtual destructor, so obs-browser's own allocator frees it.
void sc_qcef_delete(void *qcef) noexcept
{
	delete static_cast<QCef *>(qcef);
}
}
