# RPM spec for Fedora / openSUSE.
# Build with: spectool -g -R packaging/openfetch.spec && rpmbuild -ba packaging/openfetch.spec
# cargo downloads crates during %build, so build with network access
# (plain rpmbuild, or mock with --enable-network).
Name:           openfetch
Version:        0.5.0
Release:        1%{?dist}
Summary:        Fast, customisable system information and visualisation tool
License:        MIT
URL:            https://github.com/Mayaiscool01/Openfetch
Source0:        %{url}/archive/refs/tags/v%{version}.tar.gz#/%{name}-%{version}.tar.gz
BuildRequires:  cargo
BuildRequires:  rust

%description
OpenFetch shows system information beside a distro logo in the terminal, with
themes, a TOML configuration file, JSON output and optional animated logos.

%prep
# GitHub names the folder after the repo (capital O) without the leading v.
%autosetup -n Openfetch-%{version}

%build
cargo build --release --locked

%check
cargo test --release --locked

%install
install -Dm755 target/release/openfetch %{buildroot}%{_bindir}/openfetch
install -Dm644 src/default_config.toml %{buildroot}%{_datadir}/openfetch/config.toml

%files
%license LICENSE NOTICE
%{_bindir}/openfetch
%{_datadir}/openfetch/config.toml

%changelog
* Tue Nov 10 2026 Mayaiscool01 - 0.5.0-1
- Initial package
