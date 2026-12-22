gradle.settingsEvaluated {
	buildCache {
		local { isEnabled = true }
		remote<HttpBuildCache> {
			url = uri("http://127.0.0.1:5071/cache/nia/agp-9.3.2/")
			isAllowInsecureProtocol = true
			isPush = true
			credentials {
				username = "draftvm"
				password = System.getenv("DRAFTVM_GRADLE_CACHE_SECRET")
			}
		}
	}
}
