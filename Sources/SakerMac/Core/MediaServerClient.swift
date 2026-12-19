import Foundation

public enum MediaServerKind: String, Codable {
    case mountedVolume
    case webdav
    case jellyfin
}

public struct SavedMediaServer: Codable, Identifiable, Equatable {
    public let id: String
    public var name: String
    public var kind: MediaServerKind
    public var baseURL: String
    public var username: String
    public var tokenOrPassword: String
}

public struct RemoteMediaEntry: Identifiable, Equatable {
    public let id: String
    public let name: String
    public let pathOrURL: String
    public let isDirectory: Bool
    public let subtitle: String
}

/// Built-in NAS & Media Server browser supporting macOS Mounted Volumes (`/Volumes/*`),
/// WebDAV (`PROPFIND`), and Jellyfin/Emby REST libraries without requiring external tools.
public final class MediaServerClient {
    public static let shared = MediaServerClient()
    private let defaultsKey = "saker.savedMediaServers"
    private let session: URLSession

    private init() {
        let cfg = URLSessionConfiguration.ephemeral
        cfg.timeoutIntervalForRequest = 10
        self.session = URLSession(configuration: cfg)
    }

    public func savedServers() -> [SavedMediaServer] {
        guard let data = UserDefaults.standard.data(forKey: defaultsKey),
              let decoded = try? JSONDecoder().decode([SavedMediaServer].self, from: data) else {
            return []
        }
        return decoded
    }

    public func addServer(_ server: SavedMediaServer) {
        var list = savedServers().filter { $0.id != server.id }
        list.insert(server, at: 0)
        if let data = try? JSONEncoder().encode(list) {
            UserDefaults.standard.set(data, forKey: defaultsKey)
        }
    }

    public func removeServer(id: String) {
        let list = savedServers().filter { $0.id != id }
        if let data = try? JSONEncoder().encode(list) {
            UserDefaults.standard.set(data, forKey: defaultsKey)
        }
    }

    /// Lists mounted external & network volumes under `/Volumes` (excluding the root boot volume).
    public func listMountedVolumes() -> [RemoteMediaEntry] {
        let volDir = URL(fileURLWithPath: "/Volumes")
        guard let items = try? FileManager.default.contentsOfDirectory(
            at: volDir,
            includingPropertiesForKeys: [.volumeIsRootFileSystemKey, .volumeIsLocalKey],
            options: [.skipsHiddenFiles]
        ) else {
            return []
        }
        return items.compactMap { url in
            let vals = try? url.resourceValues(forKeys: [.volumeIsRootFileSystemKey, .volumeIsLocalKey])
            if vals?.volumeIsRootFileSystem == true { return nil }
            let isLocal = vals?.volumeIsLocal ?? true
            return RemoteMediaEntry(
                id: url.path,
                name: url.lastPathComponent,
                pathOrURL: url.path,
                isDirectory: true,
                subtitle: isLocal ? "External Volume" : "SMB / Network NAS"
            )
        }.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
    }

    /// Lists playable media files & subdirectories inside a mounted local/SMB folder.
    public func listDirectory(path: String) -> [RemoteMediaEntry] {
        let dir = URL(fileURLWithPath: path)
        guard let items = try? FileManager.default.contentsOfDirectory(
            at: dir,
            includingPropertiesForKeys: [.isDirectoryKey, .fileSizeKey],
            options: [.skipsHiddenFiles]
        ) else {
            return []
        }
        var dirs: [RemoteMediaEntry] = []
        var files: [RemoteMediaEntry] = []
        for url in items {
            let vals = try? url.resourceValues(forKeys: [.isDirectoryKey, .fileSizeKey])
            if vals?.isDirectory == true {
                dirs.append(RemoteMediaEntry(
                    id: url.path,
                    name: url.lastPathComponent,
                    pathOrURL: url.path,
                    isDirectory: true,
                    subtitle: "Folder"
                ))
            } else if SakerMediaRules.isMediaPath(url.path) {
                let bytes = vals?.fileSize ?? 0
                let sizeStr = ByteCountFormatter.string(fromByteCount: Int64(bytes), countStyle: .file)
                files.append(RemoteMediaEntry(
                    id: url.path,
                    name: url.lastPathComponent,
                    pathOrURL: url.path,
                    isDirectory: false,
                    subtitle: sizeStr
                ))
            }
        }
        dirs.sort { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
        files.sort { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
        return dirs + files
    }

    /// Fetches playable items from a Jellyfin / Emby server using its REST API.
    public func fetchJellyfinItems(
        server: SavedMediaServer,
        completion: @escaping (Result<[RemoteMediaEntry], Error>) -> Void
    ) {
        let cleanBase = server.baseURL.trimmingCharacters(in: CharacterSet(charactersIn: "/ "))
        let token = server.tokenOrPassword.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let url = URL(string: "\(cleanBase)/Items?Recursive=true&IncludeItemTypes=Movie,Episode,Audio&SortBy=DateCreated&SortOrder=Descending&Limit=80") else {
            completion(.failure(NSError(domain: "SakerNAS", code: 1, userInfo: [NSLocalizedDescriptionKey: "Invalid Jellyfin URL"])))
            return
        }
        var req = URLRequest(url: url)
        if !token.isEmpty {
            req.setValue("MediaBrowser Token=\"\(token)\"", forHTTPHeaderField: "Authorization")
            req.setValue(token, forHTTPHeaderField: "X-Emby-Token")
        }
        session.dataTask(with: req) { data, _, error in
            if let error {
                DispatchQueue.main.async { completion(.failure(error)) }
                return
            }
            guard let data,
                  let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let items = json["Items"] as? [[String: Any]] else {
                DispatchQueue.main.async { completion(.success([])) }
                return
            }
            let mapped: [RemoteMediaEntry] = items.compactMap { item in
                guard let id = item["Id"] as? String,
                      let name = item["Name"] as? String else { return nil }
                let type = (item["Type"] as? String) ?? "Movie"
                let endpoint = (type == "Audio") ? "Audio" : "Videos"
                var comps = URLComponents(string: "\(cleanBase)/\(endpoint)/\(id)/stream")
                var qItems = [URLQueryItem(name: "static", value: "true")]
                if !token.isEmpty {
                    qItems.append(URLQueryItem(name: "api_key", value: token))
                }
                comps?.queryItems = qItems
                guard let streamURL = comps?.url?.absoluteString else { return nil }
                return RemoteMediaEntry(
                    id: id,
                    name: name,
                    pathOrURL: streamURL,
                    isDirectory: false,
                    subtitle: type
                )
            }
            DispatchQueue.main.async { completion(.success(mapped)) }
        }.resume()
    }

    /// Lists entries from a WebDAV directory via HTTP `PROPFIND` (`Depth: 1`).
    public func fetchWebDAVDirectory(
        server: SavedMediaServer,
        subPath: String? = nil,
        completion: @escaping (Result<[RemoteMediaEntry], Error>) -> Void
    ) {
        let rawURL = subPath ?? server.baseURL
        guard let url = URL(string: rawURL) else {
            completion(.failure(NSError(domain: "SakerNAS", code: 2, userInfo: [NSLocalizedDescriptionKey: "Invalid WebDAV URL"])))
            return
        }
        var req = URLRequest(url: url)
        req.httpMethod = "PROPFIND"
        req.setValue("1", forHTTPHeaderField: "Depth")
        if !server.username.isEmpty || !server.tokenOrPassword.isEmpty {
            let cred = "\(server.username):\(server.tokenOrPassword)"
            if let b64 = cred.data(using: .utf8)?.base64EncodedString() {
                req.setValue("Basic \(b64)", forHTTPHeaderField: "Authorization")
            }
        }
        session.dataTask(with: req) { data, _, error in
            if let error {
                DispatchQueue.main.async { completion(.failure(error)) }
                return
            }
            guard let data, let xml = String(data: data, encoding: .utf8) else {
                DispatchQueue.main.async { completion(.success([])) }
                return
            }
            let entries = Self.parseWebDAVHrefs(xml: xml, baseURL: url)
            DispatchQueue.main.async { completion(.success(entries)) }
        }.resume()
    }

    private static func parseWebDAVHrefs(xml: String, baseURL: URL) -> [RemoteMediaEntry] {
        // Lightweight regex extraction of `<*:href>...</*:href>` avoiding external XML deps
        guard let regex = try? NSRegularExpression(pattern: "<(?:[A-Za-z0-9_]+:)?href>([^<]+)</(?:[A-Za-z0-9_]+:)?href>", options: [.caseInsensitive]) else {
            return []
        }
        let ns = xml as NSString
        let matches = regex.matches(in: xml, range: NSRange(location: 0, length: ns.length))
        let baseNorm = baseURL.path.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        var results: [RemoteMediaEntry] = []
        for m in matches {
            let rawHref = ns.substring(with: m.range(at: 1)).trimmingCharacters(in: .whitespacesAndNewlines)
            guard let resolved = URL(string: rawHref, relativeTo: baseURL)?.absoluteURL else { continue }
            let pathNorm = resolved.path.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
            if pathNorm == baseNorm { continue }
            let isDir = rawHref.hasSuffix("/")
            let name = resolved.lastPathComponent.removingPercentEncoding ?? resolved.lastPathComponent
            if !isDir && !SakerMediaRules.isMediaPath(name) { continue }
            results.append(RemoteMediaEntry(
                id: resolved.absoluteString,
                name: name,
                pathOrURL: resolved.absoluteString,
                isDirectory: isDir,
                subtitle: isDir ? "WebDAV Folder" : "WebDAV Media"
            ))
        }
        return results
    }
}
