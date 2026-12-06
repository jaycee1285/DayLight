declare module 'pulltorefreshjs' {
	interface PullToRefreshOptions {
		mainElement?: string | Element;
		triggerElement?: string | Element;
		distThreshold?: number;
		distMax?: number;
		instructionsPullToRefresh?: string;
		instructionsReleaseToRefresh?: string;
		instructionsRefreshing?: string;
		onRefresh?: () => void | Promise<void>;
		shouldPullToRefresh?: () => boolean;
		resistanceFunction?: (t: number) => number;
	}
	const PullToRefresh: {
		init(options?: PullToRefreshOptions): void;
		destroyAll(): void;
	};
	export default PullToRefresh;
}
